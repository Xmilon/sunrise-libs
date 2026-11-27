//! easings.net easing functions.
use std::f32::consts::PI;

const C1: f32 = 1.70158;
const C2: f32 = C1 * 1.525;
const C3: f32 = C1 + 1.0;
const C4: f32 = 2.0 * PI / 3.0;
const C5: f32 = 2.0 * PI / 4.5;

/// The family of an easing curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Sine,
    Quad,
    Cubic,
    Quart,
    Quint,
    Expo,
    Circ,
    Back,
    Elastic,
    Bounce,
}

/// How a value moves between two keyframes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    /// Holds the previous value until the next keyframe.
    Constant,
    In(Curve),
    Out(Curve),
    InOut(Curve),
}

impl Ease {
    /// Eased progress for `t` in `0..=1`.
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Ease::Linear => t,
            Ease::Constant => (t >= 1.0) as u8 as f32,
            Ease::In(c) => ease_in(c, t),
            Ease::Out(c) => ease_out(c, t),
            Ease::InOut(c) => ease_in_out(c, t),
        }
    }

    /// Reads a file's easing name: case, `_` and a leading `ease` are ignored
    /// (`EASEINOUTSINE`, `easeInOutSine`, `in_out_sine` are the same).
    pub fn parse(name: &str) -> Option<Self> {
        let n: String = name
            .chars()
            .filter(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_ascii_lowercase();
        let n = n.strip_prefix("ease").unwrap_or(&n);
        match n {
            "linear" => return Some(Ease::Linear),
            "constant" => return Some(Ease::Constant),
            _ => {}
        }
        let (kind, curve): (fn(Curve) -> Ease, &str) = if let Some(c) = n.strip_prefix("inout") {
            (Ease::InOut, c)
        } else if let Some(c) = n.strip_prefix("in") {
            (Ease::In, c)
        } else if let Some(c) = n.strip_prefix("out") {
            (Ease::Out, c)
        } else {
            return None;
        };
        let curve = match curve {
            "sine" => Curve::Sine,
            "quad" => Curve::Quad,
            "cubic" => Curve::Cubic,
            "quart" => Curve::Quart,
            "quint" => Curve::Quint,
            "expo" => Curve::Expo,
            "circ" => Curve::Circ,
            "back" => Curve::Back,
            "elastic" => Curve::Elastic,
            "bounce" => Curve::Bounce,
            _ => return None,
        };
        Some(kind(curve))
    }
}

fn ease_in(c: Curve, t: f32) -> f32 {
    match c {
        Curve::Sine => 1.0 - (t * PI / 2.0).cos(),
        Curve::Quad => t * t,
        Curve::Cubic => t.powi(3),
        Curve::Quart => t.powi(4),
        Curve::Quint => t.powi(5),
        Curve::Expo if t == 0.0 => 0.0,
        Curve::Expo => 2f32.powf(10.0 * t - 10.0),
        Curve::Circ => 1.0 - (1.0 - t * t).sqrt(),
        Curve::Back => C3 * t.powi(3) - C1 * t * t,
        Curve::Elastic if t == 0.0 || t == 1.0 => t,
        Curve::Elastic => -2f32.powf(10.0 * t - 10.0) * ((10.0 * t - 10.75) * C4).sin(),
        Curve::Bounce => 1.0 - bounce_out(1.0 - t),
    }
}

fn ease_out(c: Curve, t: f32) -> f32 {
    match c {
        Curve::Elastic if t == 0.0 || t == 1.0 => t,
        Curve::Elastic => 2f32.powf(-10.0 * t) * ((10.0 * t - 0.75) * C4).sin() + 1.0,
        Curve::Bounce => bounce_out(t),
        // For every other family out(t) = 1 - in(1 - t).
        _ => 1.0 - ease_in(c, 1.0 - t),
    }
}

fn ease_in_out(c: Curve, t: f32) -> f32 {
    match c {
        Curve::Back if t < 0.5 => (2.0 * t).powi(2) * ((C2 + 1.0) * 2.0 * t - C2) / 2.0,
        Curve::Back => ((2.0 * t - 2.0).powi(2) * ((C2 + 1.0) * (2.0 * t - 2.0) + C2) + 2.0) / 2.0,
        Curve::Elastic if t == 0.0 || t == 1.0 => t,
        Curve::Elastic if t < 0.5 => {
            -(2f32.powf(20.0 * t - 10.0) * ((20.0 * t - 11.125) * C5).sin()) / 2.0
        }
        Curve::Elastic => {
            2f32.powf(-20.0 * t + 10.0) * ((20.0 * t - 11.125) * C5).sin() / 2.0 + 1.0
        }
        _ if t < 0.5 => ease_in(c, 2.0 * t) / 2.0,
        _ => 1.0 - ease_in(c, 2.0 - 2.0 * t) / 2.0,
    }
}

fn bounce_out(t: f32) -> f32 {
    const N: f32 = 7.5625;
    const D: f32 = 2.75;
    if t < 1.0 / D {
        N * t * t
    } else if t < 2.0 / D {
        let t = t - 1.5 / D;
        N * t * t + 0.75
    } else if t < 2.5 / D {
        let t = t - 2.25 / D;
        N * t * t + 0.9375
    } else {
        let t = t - 2.625 / D;
        N * t * t + 0.984375
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values at 0.25, 0.5 and 0.75 from the easings.net formulas, computed separately.
    #[rustfmt::skip]
    const TABLE: [(Ease, f32, f32, f32); 30] = [
        (Ease::In(Curve::Sine), 0.076120, 0.292893, 0.617317),
        (Ease::In(Curve::Quad), 0.062500, 0.250000, 0.562500),
        (Ease::In(Curve::Cubic), 0.015625, 0.125000, 0.421875),
        (Ease::In(Curve::Quart), 0.003906, 0.062500, 0.316406),
        (Ease::In(Curve::Quint), 0.000977, 0.031250, 0.237305),
        (Ease::In(Curve::Expo), 0.005524, 0.031250, 0.176777),
        (Ease::In(Curve::Circ), 0.031754, 0.133975, 0.338562),
        (Ease::In(Curve::Back), -0.064137, -0.087698, 0.182590),
        (Ease::In(Curve::Elastic), -0.005524, -0.015625, 0.088388),
        (Ease::In(Curve::Bounce), 0.027344, 0.234375, 0.527344),
        (Ease::Out(Curve::Sine), 0.382683, 0.707107, 0.923880),
        (Ease::Out(Curve::Quad), 0.437500, 0.750000, 0.937500),
        (Ease::Out(Curve::Cubic), 0.578125, 0.875000, 0.984375),
        (Ease::Out(Curve::Quart), 0.683594, 0.937500, 0.996094),
        (Ease::Out(Curve::Quint), 0.762695, 0.968750, 0.999023),
        (Ease::Out(Curve::Expo), 0.823223, 0.968750, 0.994476),
        (Ease::Out(Curve::Circ), 0.661438, 0.866025, 0.968246),
        (Ease::Out(Curve::Back), 0.817410, 1.087697, 1.064137),
        (Ease::Out(Curve::Elastic), 0.911612, 1.015625, 1.005524),
        (Ease::Out(Curve::Bounce), 0.472656, 0.765625, 0.972656),
        (Ease::InOut(Curve::Sine), 0.146447, 0.500000, 0.853553),
        (Ease::InOut(Curve::Quad), 0.125000, 0.500000, 0.875000),
        (Ease::InOut(Curve::Cubic), 0.062500, 0.500000, 0.937500),
        (Ease::InOut(Curve::Quart), 0.031250, 0.500000, 0.968750),
        (Ease::InOut(Curve::Quint), 0.015625, 0.500000, 0.984375),
        (Ease::InOut(Curve::Expo), 0.015625, 0.500000, 0.984375),
        (Ease::InOut(Curve::Circ), 0.066987, 0.500000, 0.933013),
        (Ease::InOut(Curve::Back), -0.099682, 0.500000, 1.099682),
        (Ease::InOut(Curve::Elastic), 0.011969, 0.500000, 0.988031),
        (Ease::InOut(Curve::Bounce), 0.117188, 0.500000, 0.882812),
    ];

    #[test]
    fn every_ease_hits_the_formulas() {
        for (e, a, b, c) in TABLE {
            assert!(e.apply(0.0).abs() < 1e-5, "{e:?} at 0");
            assert!((e.apply(1.0) - 1.0).abs() < 1e-5, "{e:?} at 1");
            for (t, want) in [(0.25, a), (0.5, b), (0.75, c)] {
                assert!(
                    (e.apply(t) - want).abs() < 2e-5,
                    "{e:?} at {t}: {}",
                    e.apply(t)
                );
            }
        }
        assert_eq!(Ease::Linear.apply(0.5), 0.5);
        assert_eq!(
            (
                Ease::Constant.apply(0.0),
                Ease::Constant.apply(0.5),
                Ease::Constant.apply(1.0)
            ),
            (0.0, 0.0, 1.0)
        );
    }

    #[test]
    fn parses_names_of_every_spelling() {
        assert_eq!(Ease::parse("EASEINOUTSINE"), Some(Ease::InOut(Curve::Sine)));
        assert_eq!(Ease::parse("easeOutBounce"), Some(Ease::Out(Curve::Bounce)));
        assert_eq!(Ease::parse("LINEAR"), Some(Ease::Linear));
        assert_eq!(Ease::parse("easeInWobble"), None);
    }
}
