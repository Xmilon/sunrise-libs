//! owo's XML UI models: `assets/<namespace>/owo_ui/<name>.xml`, built into component trees.
use crate::components::*;
use crate::containers::*;
use crate::layout::*;
use mod_api::{
    AddClientReloadListenersEvent, ClientReloadContext, ClientReloadListener,
    ClientReloadListenerContext, FileToIdConverter, Identifier, ReloadResourceError, Text,
};
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

/// A model that cannot be read or built: the file, the offending element and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelError {
    pub file: String,
    pub element: String,
    pub message: String,
}
impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: <{}>: {}", self.file, self.element, self.message)
    }
}
impl std::error::Error for ModelError {}

static MODELS: LazyLock<Mutex<HashMap<String, Arc<Model>>>> = LazyLock::new(Default::default);

/// The model loaded from `assets/<namespace>/owo_ui/<name>.xml` as `<namespace>:<name>`.
pub fn model(id: &str) -> Option<Arc<Model>> {
    MODELS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
}

pub struct Model {
    file: String,
    src: String,
    /// Each template's body, as a range of `src`.
    templates: HashMap<String, Range<usize>>,
}

struct Cx<'a> {
    model: &'a Model,
    depth: u32,
}

const MAX_DEPTH: u32 = 16;

impl Model {
    /// Reads and validates `src`; `file` only names it in errors.
    pub fn parse(file: &str, src: &str) -> Result<Model, ModelError> {
        let fail = |element: &str, message: String| ModelError {
            file: file.into(),
            element: element.into(),
            message,
        };
        let doc = Document::parse(src).map_err(|e| fail("xml", e.to_string()))?;
        let root = doc.root_element();
        if !root.has_tag_name("owo-ui") {
            return Err(fail(
                root.tag_name().name(),
                "the root element must be <owo-ui>".into(),
            ));
        }
        let mut templates = HashMap::new();
        for t in root
            .children()
            .filter(|n| n.has_tag_name("templates"))
            .flat_map(|n| n.children())
            .filter(Node::is_element)
        {
            let name = t.attribute("name").filter(|_| t.has_tag_name("template"));
            let (Some(name), Some(first), Some(last)) = (name, t.first_child(), t.last_child())
            else {
                return Err(fail(
                    t.tag_name().name(),
                    "templates are <template name=\"..\"> with a body".into(),
                ));
            };
            templates.insert(name.to_owned(), first.range().start..last.range().end);
        }
        let model = Model {
            file: file.into(),
            src: src.into(),
            templates,
        };
        model.root(&Cx {
            model: &model,
            depth: 0,
        })?;
        Ok(model)
    }

    fn root(&self, cx: &Cx) -> Result<Box<dyn Component>, ModelError> {
        let doc = Document::parse(&self.src).map_err(|e| self.err("xml", e.to_string()))?;
        let components = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name("components"));
        let first = components.and_then(|c| c.children().find(Node::is_element));
        let first =
            first.ok_or_else(|| self.err("components", "needs a component inside".into()))?;
        build(first, cx)
    }
    fn err(&self, element: &str, message: String) -> ModelError {
        ModelError {
            file: self.file.clone(),
            element: element.into(),
            message,
        }
    }

    /// The first component of `<components>`.
    pub fn build_boxed(&self) -> Result<Box<dyn Component>, ModelError> {
        self.root(&Cx {
            model: self,
            depth: 0,
        })
    }
    /// [`Self::build_boxed`] as a `T`, such as a `Container`.
    pub fn build<T: Component>(&self) -> Result<T, ModelError> {
        self.downcast("components", self.build_boxed()?)
    }
    /// Template `name` with each `{{key}}` replaced by its value.
    pub fn expand_template<T: Component>(
        &self,
        name: &str,
        params: &[(&str, &str)],
    ) -> Result<T, ModelError> {
        let params: Vec<_> = params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        self.downcast(
            name,
            expand(
                &Cx {
                    model: self,
                    depth: 0,
                },
                name,
                &params,
            )?,
        )
    }
    fn downcast<T: Component>(
        &self,
        element: &str,
        c: Box<dyn Component>,
    ) -> Result<T, ModelError> {
        c.into_any()
            .downcast::<T>()
            .map(|b| *b)
            .map_err(|_| self.err(element, "is not the requested component type".into()))
    }
}

fn expand(
    cx: &Cx,
    name: &str,
    params: &[(String, String)],
) -> Result<Box<dyn Component>, ModelError> {
    let m = cx.model;
    let body = m
        .templates
        .get(name)
        .ok_or_else(|| m.err("template", format!("no template named {name:?}")))?;
    if cx.depth >= MAX_DEPTH {
        return Err(m.err("template", format!("{name:?} expands itself without end")));
    }
    let mut text = m.src[body.clone()].to_owned();
    for (k, v) in params {
        text = text.replace(&format!("{{{{{k}}}}}"), v);
    }
    let wrapped = format!("<t>{text}</t>");
    let doc =
        Document::parse(&wrapped).map_err(|e| m.err(&format!("template {name}"), e.to_string()))?;
    let mut elements = doc.root_element().children().filter(Node::is_element);
    let (Some(root), None) = (elements.next(), elements.next()) else {
        return Err(m.err(name, "a template holds exactly one component".into()));
    };
    build(
        root,
        &Cx {
            model: m,
            depth: cx.depth + 1,
        },
    )
}

struct Props<'a, 'b, 'c> {
    n: Node<'a, 'b>,
    cx: &'c Cx<'c>,
}
impl<'a, 'b, 'c> Props<'a, 'b, 'c> {
    fn err(&self, element: &str, message: impl Into<String>) -> ModelError {
        self.cx.model.err(element, message.into())
    }
    fn tag(&self) -> &'a str {
        self.n.tag_name().name()
    }
    fn allow(&self, extra: &[&str]) -> Result<(), ModelError> {
        const COMMON: [&str; 4] = ["sizing", "margins", "tooltip-text", "id"];
        match self.n.children().filter(Node::is_element).find(|c| {
            !COMMON.contains(&c.tag_name().name()) && !extra.contains(&c.tag_name().name())
        }) {
            Some(c) => Err(self.err(
                self.tag(),
                format!("unknown property <{}>", c.tag_name().name()),
            )),
            None => Ok(()),
        }
    }
    fn el(&self, name: &str) -> Option<Node<'a, 'b>> {
        self.n.children().find(|c| c.has_tag_name(name))
    }
    fn text(&self, name: &str) -> Option<String> {
        match self.el(name) {
            Some(e) => Some(
                e.children()
                    .filter_map(|c| c.text())
                    .collect::<String>()
                    .trim()
                    .to_owned(),
            ),
            None => self.n.attribute(name).map(str::to_owned),
        }
    }
    fn num(&self, name: &str) -> Result<Option<f32>, ModelError> {
        self.text(name)
            .map(|t| {
                t.parse()
                    .map_err(|_| self.err(name, format!("{t:?} is not a number")))
            })
            .transpose()
    }
    fn flag(&self, name: &str) -> Result<Option<bool>, ModelError> {
        self.text(name)
            .map(|t| {
                t.parse()
                    .map_err(|_| self.err(name, format!("{t:?} is not true or false")))
            })
            .transpose()
    }
    fn label(&self, name: &str) -> Option<Text> {
        let (t, e) = (self.text(name)?, self.el(name));
        let translate =
            e.map_or(self.n.attribute("translate"), |e| e.attribute("translate")) == Some("true");
        Some(if translate {
            Text::translate(t, vec![])
        } else {
            Text::literal(t)
        })
    }
    fn color(&self, name: &str) -> Result<Option<Color>, ModelError> {
        self.text(name)
            .map(|t| {
                parse_color(&t).ok_or_else(|| self.err(name, format!("{t:?} is not a colour")))
            })
            .transpose()
    }

    fn common(&self, base: &mut Base) -> Result<(), ModelError> {
        if let Some(s) = self.el("sizing") {
            for a in s.children().filter(Node::is_element) {
                match a.tag_name().name() {
                    "horizontal" => base.hs = self.sizing(a)?,
                    "vertical" => base.vs = self.sizing(a)?,
                    other => {
                        return Err(self.err(other, "sizing holds <horizontal> and <vertical>"));
                    }
                }
            }
        }
        if let Some(m) = self.el("margins") {
            base.margins = self.insets(m)?;
        }
        base.tooltip = self.label("tooltip-text").or(base.tooltip.take());
        base.id = self.text("id").or(base.id.take());
        Ok(())
    }
    fn sizing(&self, n: Node) -> Result<Sizing, ModelError> {
        let name = n.tag_name().name();
        let text = n.text().unwrap_or("").trim();
        let value = if text.is_empty() {
            None
        } else {
            Some(
                text.parse::<f32>()
                    .map_err(|_| self.err(name, format!("{text:?} is not a number")))?,
            )
        };
        match n.attribute("method") {
            Some("fixed") => value
                .map(Sizing::Fixed)
                .ok_or_else(|| self.err(name, "fixed sizing needs a pixel size")),
            Some("content") => Ok(Sizing::Content(value.unwrap_or(0.0))),
            Some("fill") => Ok(Sizing::Fill(value.unwrap_or(100.0))),
            Some("expand") => Ok(Sizing::Expand(value.unwrap_or(100.0))),
            other => Err(self.err(
                name,
                format!("method must be fixed, content, fill or expand, not {other:?}"),
            )),
        }
    }
    fn insets(&self, n: Node) -> Result<Insets, ModelError> {
        let mut i = Insets::default();
        for c in n.children().filter(Node::is_element) {
            let name = c.tag_name().name();
            let v: f32 = c
                .text()
                .unwrap_or("")
                .trim()
                .parse()
                .map_err(|_| self.err(name, "is not a number"))?;
            match name {
                "all" => i = Insets::all(v),
                "top" => i.top = v,
                "bottom" => i.bottom = v,
                "left" => i.left = v,
                "right" => i.right = v,
                "horizontal" => (i.left, i.right) = (v, v),
                "vertical" => (i.top, i.bottom) = (v, v),
                _ => {
                    return Err(self.err(
                        name,
                        "insets hold all, top, bottom, left, right, horizontal and vertical",
                    ));
                }
            }
        }
        Ok(i)
    }
    fn surface(&self, n: Node) -> Result<Surface, ModelError> {
        let mut out: Option<Surface> = None;
        for c in n.children().filter(Node::is_element) {
            let name = c.tag_name().name();
            let color = || {
                c.text()
                    .and_then(|t| parse_color(t.trim()))
                    .ok_or_else(|| self.err(name, "needs a colour"))
            };
            let s = match name {
                "panel" => Surface::panel(),
                "dark-panel" => Surface::dark_panel(),
                "panel-inset" => Surface::panel_inset(),
                "vanilla-translucent" => Surface::vanilla_translucent(),
                "tooltip" => Surface::tooltip(),
                "flat" => Surface::flat(color()?),
                "outline" => Surface::outline(color()?),
                _ => return Err(self.err(name, "unknown surface")),
            };
            out = Some(match out {
                Some(o) => o.and(s),
                None => s,
            });
        }
        out.ok_or_else(|| self.err("surface", "is empty"))
    }

    /// Applies the container properties and builds `<children>` into it.
    fn fill(&self, mut c: Container) -> Result<Container, ModelError> {
        if let Some(p) = self.el("padding") {
            c = c.padding(self.insets(p)?);
        }
        if let Some(g) = self.num("gap")? {
            c = c.gap(g);
        }
        if let Some(s) = self.el("surface") {
            c = c.surface(self.surface(s)?);
        }
        let ha = match self.text("horizontal-alignment").as_deref() {
            None | Some("left") => HorizontalAlignment::Left,
            Some("center") => HorizontalAlignment::Center,
            Some("right") => HorizontalAlignment::Right,
            Some(o) => {
                return Err(self.err(
                    "horizontal-alignment",
                    format!("{o:?} is not left, center or right"),
                ));
            }
        };
        let va = match self.text("vertical-alignment").as_deref() {
            None | Some("top") => VerticalAlignment::Top,
            Some("center") => VerticalAlignment::Center,
            Some("bottom") => VerticalAlignment::Bottom,
            Some(o) => {
                return Err(self.err(
                    "vertical-alignment",
                    format!("{o:?} is not top, center or bottom"),
                ));
            }
        };
        c = c.alignment(ha, va);
        if let Some(kids) = self.el("children") {
            for k in kids.children().filter(Node::is_element) {
                c.add_boxed(build(k, self.cx)?);
            }
        }
        Ok(c)
    }
    fn alignment(&self, name: &str) -> Result<Option<usize>, ModelError> {
        let opts = [["left", "top"], ["center", "center"], ["right", "bottom"]];
        self.text(name)
            .map(|t| {
                opts.iter()
                    .position(|o| o.contains(&t.as_str()))
                    .ok_or_else(|| self.err(name, format!("{t:?} is not an alignment")))
            })
            .transpose()
    }
}

fn parse_color(t: &str) -> Option<Color> {
    let named = [
        ("white", Color::WHITE),
        ("black", Color::BLACK),
        ("gray", Color::GRAY),
        ("red", Color::RED),
        ("green", Color::GREEN),
        ("blue", Color::BLUE),
        ("yellow", Color::YELLOW),
    ];
    if let Some((_, c)) = named.iter().find(|(n, _)| *n == t) {
        return Some(*c);
    }
    let hex = t.strip_prefix('#')?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Color::from_rgb(v)),
        8 => Some(Color::from_argb(v)),
        _ => None,
    }
}

fn build(n: Node, cx: &Cx) -> Result<Box<dyn Component>, ModelError> {
    let p = Props { n, cx };
    const CONTAINER: [&str; 6] = [
        "children",
        "padding",
        "gap",
        "surface",
        "horizontal-alignment",
        "vertical-alignment",
    ];
    let (fill, content) = (Sizing::Fill(100.0), Sizing::Content(0.0));
    let mut comp: Box<dyn Component> = match p.tag() {
        "template" => {
            let name = n
                .attribute("name")
                .ok_or_else(|| p.err("template", "needs a name"))?;
            let params: Vec<_> = n
                .children()
                .filter(Node::is_element)
                .map(|c| {
                    (
                        c.tag_name().name().to_owned(),
                        c.children()
                            .filter_map(|t| t.text())
                            .collect::<String>()
                            .trim()
                            .to_owned(),
                    )
                })
                .collect();
            return expand(cx, name, &params);
        }
        "flow-layout" => {
            p.allow(&CONTAINER)?;
            let flow = match n.attribute("direction") {
                Some("horizontal") => horizontal_flow(content, content),
                Some("vertical") | None => vertical_flow(content, content),
                Some(o) => {
                    return Err(p.err(
                        "flow-layout",
                        format!("direction is vertical or horizontal, not {o:?}"),
                    ));
                }
            };
            Box::new(p.fill(flow)?)
        }
        "stack-layout" => {
            p.allow(&CONTAINER)?;
            Box::new(p.fill(stack(content, content))?)
        }
        "grid-layout" => {
            p.allow(&CONTAINER)?;
            let dim = |name: &str| {
                n.attribute(name)
                    .and_then(|v| v.parse::<usize>().ok())
                    .ok_or_else(|| {
                        p.err(
                            "grid-layout",
                            format!("needs a whole number {name} attribute"),
                        )
                    })
            };
            Box::new(p.fill(grid(content, content, dim("rows")?, dim("columns")?))?)
        }
        "collapsible" => {
            p.allow(&[&CONTAINER[..], &["text", "expanded"]].concat())?;
            let title = p.label("text").unwrap_or_default();
            let open = p.flag("expanded")?.unwrap_or(true);
            Box::new(p.fill(collapsible(content, content, title, open))?)
        }
        "scroll" => {
            p.allow(&CONTAINER)?;
            let make = match n.attribute("direction") {
                Some("horizontal") => horizontal_scroll,
                Some("vertical") | None => vertical_scroll,
                Some(o) => {
                    return Err(p.err(
                        "scroll",
                        format!("direction is vertical or horizontal, not {o:?}"),
                    ));
                }
            };
            let style = match n.attribute("scrollbar") {
                Some("flat") => ScrollbarStyle::Flat,
                Some("thin") => ScrollbarStyle::Thin,
                Some("vanilla") | None => ScrollbarStyle::Vanilla,
                Some(o) => {
                    return Err(p.err(
                        "scroll",
                        format!("scrollbar is vanilla, flat or thin, not {o:?}"),
                    ));
                }
            };
            let mut c = make(fill, fill, spacer()).scrollbar(style);
            c.clear_children();
            Box::new(p.fill(c)?)
        }
        "label" => {
            p.allow(&[
                "text",
                "color",
                "shadow",
                "max-width",
                "horizontal-text-alignment",
                "vertical-text-alignment",
            ])?;
            let mut l = label(p.label("text").unwrap_or_default());
            l = l
                .color(p.color("color")?.unwrap_or(Color::WHITE))
                .shadow(p.flag("shadow")?.unwrap_or(false));
            if let Some(w) = p.num("max-width")? {
                l = l.max_width(w);
            }
            let ha = [
                HorizontalAlignment::Left,
                HorizontalAlignment::Center,
                HorizontalAlignment::Right,
            ];
            let va = [
                VerticalAlignment::Top,
                VerticalAlignment::Center,
                VerticalAlignment::Bottom,
            ];
            Box::new(
                l.text_alignment(
                    p.alignment("horizontal-text-alignment")?
                        .map_or(ha[0], |i| ha[i]),
                    p.alignment("vertical-text-alignment")?
                        .map_or(va[0], |i| va[i]),
                ),
            )
        }
        "button" => {
            p.allow(&["text"])?;
            Box::new(button(p.label("text").unwrap_or_default(), || {}))
        }
        "checkbox" => {
            p.allow(&["text", "checked"])?;
            Box::new(
                checkbox(p.label("text").unwrap_or_default())
                    .checked(p.flag("checked")?.unwrap_or(false)),
            )
        }
        "slider" => {
            p.allow(&["min", "max", "value", "discrete"])?;
            let (min, max) = (
                p.num("min")?.unwrap_or(0.0) as f64,
                p.num("max")?.unwrap_or(1.0) as f64,
            );
            let s = if p.flag("discrete")?.unwrap_or(false) {
                discrete_slider(min, max)
            } else {
                slider().range(min, max)
            };
            Box::new(s.value(p.num("value")?.map_or(min, |v| v as f64)))
        }
        "text-box" => {
            p.allow(&["text"])?;
            Box::new(text_box(Sizing::Fixed(100.0)).text(&p.text("text").unwrap_or_default()))
        }
        "texture" => {
            p.allow(&[
                "texture",
                "u",
                "v",
                "region-width",
                "region-height",
                "texture-width",
                "texture-height",
            ])?;
            let id = p
                .text("texture")
                .ok_or_else(|| p.err("texture", "needs a <texture> id"))?;
            if Identifier::parse(&id).is_err() {
                return Err(p.err("texture", format!("{id:?} is not an identifier")));
            }
            let n = |name: &str, default: f32| p.num(name).map(|v| v.unwrap_or(default));
            let (tw, th) = (n("texture-width", 256.0)?, n("texture-height", 256.0)?);
            let (w, h) = (n("region-width", tw)?, n("region-height", th)?);
            Box::new(texture(
                &id,
                n("u", 0.0)?,
                n("v", 0.0)?,
                w as i32,
                h as i32,
                tw as i32,
                th as i32,
            ))
        }
        "item" => {
            p.allow(&["item", "count"])?;
            let id = p
                .text("item")
                .ok_or_else(|| p.err("item", "needs an <item> id"))?;
            let count = p.num("count")?.unwrap_or(1.0) as u32;
            Box::new(item_by_id(&id, count))
        }
        "box" => {
            p.allow(&["color", "end-color"])?;
            let top = p.color("color")?.unwrap_or(Color::WHITE);
            Box::new(box_(0.0, 0.0).gradient(top, p.color("end-color")?.unwrap_or(top)))
        }
        "spacer" => {
            p.allow(&[])?;
            Box::new(spacer())
        }
        other => return Err(p.err(other, "unknown element")),
    };
    // Leaves start 0 by 0 or at their natural size; the model's <sizing> overrides either.
    p.common(comp.base_mut())?;
    Ok(comp)
}

struct Loader;
impl ClientReloadListener for Loader {
    fn prepare(
        &self,
        context: &ClientReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let mut loaded = HashMap::new();
        for id in context.list() {
            let name = id.to_string();
            let parsed = context
                .read(id)
                .ok_or_else(|| format!("{name}: unreadable"))
                .and_then(|b| std::str::from_utf8(b).map_err(|e| format!("{name}: {e}")))
                .and_then(|text| Model::parse(&name, text).map_err(|e| e.to_string()));
            // Like vanilla's JSON listeners: log the bad file, keep the rest.
            match parsed {
                Ok(m) => drop(loaded.insert(name, Arc::new(m))),
                Err(e) => log::warn!("owo: skipped model {e}"),
            }
        }
        Ok(Box::new(move || {
            *MODELS.lock().unwrap_or_else(|e| e.into_inner()) = loaded
        }))
    }
}

pub(crate) fn register(
    _cx: &dyn ClientReloadListenerContext,
    event: &mut AddClientReloadListenersEvent<'_>,
) {
    let (Ok(id), Ok(files)) = (
        Identifier::parse("owo:owo_ui"),
        FileToIdConverter::new("owo_ui", ".xml"),
    ) else {
        return;
    };
    if let Err(e) = event.listeners.add_listener(id, files, Arc::new(Loader)) {
        log::warn!("owo: model loader not registered: {e:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = r##"<owo-ui>
  <components>
    <flow-layout direction="vertical">
      <children>
        <label id="title"><text>Hello</text><color>#ff0000</color></label>
        <flow-layout direction="horizontal">
          <gap>4</gap>
          <padding><all>5</all></padding>
          <surface><panel/><outline>white</outline></surface>
          <sizing><horizontal method="fill">50</horizontal><vertical method="fixed">30</vertical></sizing>
          <children>
            <button id="ok"><text>OK</text></button>
            <template name="row"><name>Bob</name></template>
          </children>
        </flow-layout>
        <scroll direction="vertical" scrollbar="flat"><children><box><sizing><vertical method="fixed">200</vertical></sizing></box></children></scroll>
      </children>
    </flow-layout>
  </components>
  <templates>
    <template name="row"><label id="who"><text>Name: {{name}}</text></label></template>
    <template name="loop"><template name="loop"/></template>
  </templates>
</owo-ui>"##;

    #[test]
    fn a_full_model_builds_the_expected_tree() {
        let model = Model::parse("t:full", MODEL).unwrap();
        let mut root: Container = model.build().unwrap();
        root.inflate(&Mono, [400.0, 300.0]);
        root.mount(0.0, 0.0);
        assert_eq!(root.child_by_id::<Label>("title").unwrap().rect()[3], LINE);
        assert!(root.child_by_id::<Button>("ok").is_some());
        // The template inside the row expanded to a label with its parameter filled in.
        assert!(root.child_by_id::<Label>("who").is_some());
        // The row: fill 50 of 400, fixed 30 high, padded by 5.
        let ok = root.child_by_id::<Button>("ok").unwrap().rect();
        assert_eq!((ok[0], ok[1]), (5.0, 5.0 + LINE + 0.0));
    }

    #[test]
    fn templates_expand_their_params() {
        let model = Model::parse("t:full", MODEL).unwrap();
        let mut l: Label = model.expand_template("row", &[("name", "Ada")]).unwrap();
        l.inflate(&Mono, [100.0, 100.0]);
        assert_eq!(l.rect()[2], "Name: Ada".len() as f32 * 6.0);
        assert!(model.expand_template::<Button>("row", &[]).is_err());
    }

    #[test]
    fn malformed_models_are_refused_with_file_and_element() {
        let e = Model::parse(
            "t:bad",
            "<owo-ui><components><label><bogus/></label></components></owo-ui>",
        )
        .err()
        .unwrap();
        assert_eq!((e.file.as_str(), e.element.as_str()), ("t:bad", "label"));
        assert!(e.to_string().starts_with("t:bad: <label>:"));
        let e = Model::parse("t:bad", "<owo-ui><components><flow-layout><sizing><horizontal method=\"wide\">1</horizontal></sizing></flow-layout></components></owo-ui>").err().unwrap();
        assert_eq!(e.element, "horizontal");
        let e = Model::parse("t:bad", "<owo-ui><components><label>")
            .err()
            .unwrap();
        assert_eq!(e.element, "xml");
        let e = Model::parse("t:bad", "<ui/>").err().unwrap();
        assert_eq!(e.element, "ui");
        let model = Model::parse("t:loop", MODEL).unwrap();
        assert!(
            model
                .expand_template::<Container>("loop", &[])
                .err()
                .unwrap()
                .message
                .contains("without end")
        );
    }
}
