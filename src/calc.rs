//! What the launcher works out: `12.5 * 3`, `20% of 80`, `sqrt(2)`, `5 km in mi`, `20 c to f`.

/// None: it is no calculation. A number by itself is none either.
pub fn answer(typed: &str) -> Option<String> {
    let text = typed.trim().trim_end_matches('=').trim().to_lowercase();
    convert(&text).or_else(|| {
        let mut p = Parser { rest: &text, did: false };
        let n = p.sum()?;
        p.space();
        (p.rest.is_empty() && p.did && n.is_finite()).then(|| number(n))
    })
}

/// Ten digits are enough, and hide that 0.1 + 0.2 is not quite 0.3.
fn number(n: f64) -> String {
    let size = n.abs();
    if size != 0.0 && !(1e-6..1e15).contains(&size) {
        return format!("{n:.6e}");
    }
    let digits = if size >= 1.0 { 10usize.saturating_sub(size.log10() as usize + 1) } else { 10 };
    let text = format!("{n:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

struct Parser<'a> {
    rest: &'a str,
    /// There was something to work out.
    did: bool,
}

impl Parser<'_> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn eat(&mut self, what: &str) -> bool {
        self.space();
        let rest = self.rest.strip_prefix(what);
        // (A word is all of it: `of`, not `offer`.)
        let word = what.ends_with(char::is_alphabetic);
        let rest = rest.filter(|r| !word || !r.starts_with(char::is_alphabetic));
        self.rest = rest.unwrap_or(self.rest);
        self.did |= rest.is_some() && what != "(" && what != ")";
        rest.is_some()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut n = self.product()?.0;
        loop {
            let sign = if self.eat("+") {
                1.0
            } else if self.eat("-") {
                -1.0
            } else {
                return Some(n);
            };
            // 80 + 10% is 88.
            let (by, percent) = self.product()?;
            n += sign * if percent { n * by } else { by };
        }
    }

    /// And whether it is a percentage by itself.
    fn product(&mut self) -> Option<(f64, bool)> {
        let (mut n, mut percent) = self.signed()?;
        loop {
            let by = |s: &mut Self| s.signed().map(|n| n.0);
            n = if self.eat("*") || self.eat("x") || self.eat("of") {
                n * by(self)?
            } else if self.eat("/") {
                n / by(self)?
            } else if self.eat("mod") {
                n.rem_euclid(by(self)?)
            } else {
                return Some((n, percent));
            };
            percent = false;
        }
    }

    fn signed(&mut self) -> Option<(f64, bool)> {
        self.space();
        if let Some(rest) = self.rest.strip_prefix('-') {
            self.rest = rest;
            return self.signed().map(|(n, p)| (-n, p));
        }
        let n = self.one()?;
        if self.eat("^") {
            return Some((n.powf(self.signed()?.0), false));
        }
        let percent = self.eat("%");
        Some((if percent { n / 100.0 } else { n }, percent))
    }

    fn one(&mut self) -> Option<f64> {
        self.space();
        if self.eat("(") {
            let n = self.sum()?;
            // (The last ones are often left out.)
            return (self.eat(")") || self.rest.is_empty()).then_some(n);
        }
        let end = self.rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(self.rest.len());
        if end > 0 {
            let (digits, rest) = self.rest.split_at(end);
            self.rest = rest;
            return digits.replace(',', ".").parse().ok();
        }
        let end = self.rest.find(|c: char| !c.is_alphabetic()).unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        match name {
            "pi" => return Some(std::f64::consts::PI),
            "e" => return Some(std::f64::consts::E),
            _ => (),
        }
        let work = match name {
            "sqrt" => f64::sqrt,
            "sin" => f64::sin,
            "cos" => f64::cos,
            "tan" => f64::tan,
            "ln" => f64::ln,
            "log" => f64::log10,
            "abs" => f64::abs,
            "round" => f64::round,
            _ => return None,
        };
        self.did = true;
        self.one().map(work)
    }
}

/// What can be turned into each other: how many of the first each is.
const UNITS: [&[(&str, f64)]; 12] = [
    &[
        ("m", 1.0),
        ("km", 1e3),
        ("cm", 1e-2),
        ("mm", 1e-3),
        ("mi", 1609.344),
        ("yd", 0.9144),
        ("ft", 0.3048),
        ("in", 0.0254),
        ("um", 1e-6),
        ("nm", 1e-9),
        ("nmi", 1852.0),
        ("ly", 9.460_730_472_580_8e15),
    ],
    &[
        ("kg", 1.0),
        ("g", 1e-3),
        ("mg", 1e-6),
        ("t", 1e3),
        ("lb", 0.453_592_37),
        ("oz", 0.028_349_523),
        ("st", 6.350_293_18),
    ],
    &[
        ("l", 1.0),
        ("ml", 1e-3),
        ("cl", 1e-2),
        ("dl", 0.1),
        ("m3", 1e3),
        ("gal", 3.785_411_784),
        ("pt", 0.473_176_473),
        ("cup", 0.236_588_236),
        ("floz", 0.029_573_53),
        ("tbsp", 0.014_786_765),
        ("tsp", 0.004_928_922),
    ],
    &[("m2", 1.0), ("km2", 1e6), ("ha", 1e4), ("acre", 4_046.856_422), ("ft2", 0.092_903_04)],
    &[("s", 1.0), ("ms", 1e-3), ("min", 60.0), ("h", 3600.0), ("d", 86400.0), ("wk", 604_800.0), ("yr", 31_557_600.0)],
    &[
        ("b", 1.0),
        ("kb", 1e3),
        ("mb", 1e6),
        ("gb", 1e9),
        ("tb", 1e12),
        ("kib", 1024.0),
        ("mib", 1_048_576.0),
        ("gib", 1_073_741_824.0),
        ("tib", 1_099_511_627_776.0),
        ("kbit", 125.0),
        ("mbit", 125e3),
        ("gbit", 125e6),
    ],
    &[("m/s", 1.0), ("km/h", 1.0 / 3.6), ("mph", 0.44704), ("kn", 0.514_444_444)],
    &[
        ("j", 1.0),
        ("kj", 1e3),
        ("mj", 1e6),
        ("cal", 4.184),
        ("kcal", 4184.0),
        ("wh", 3600.0),
        ("kwh", 3.6e6),
        ("btu", 1_055.055_852_62),
    ],
    &[("w", 1.0), ("kw", 1e3), ("mw", 1e6), ("hp", 745.699_871_58), ("pk", 735.498_75)],
    &[
        ("pa", 1.0),
        ("hpa", 100.0),
        ("kpa", 1e3),
        ("bar", 1e5),
        ("mbar", 100.0),
        ("psi", 6_894.757_293),
        ("atm", 101_325.0),
        ("mmhg", 133.322_387),
    ],
    &[("deg", 1.0), ("rad", 180.0 / std::f64::consts::PI), ("grad", 0.9), ("turn", 360.0)],
    // (The last, see `convert`.)
    &[("c", 1.0), ("f", 1.0), ("k", 1.0)],
];

/// What people write for them too.
const ALSO: [(&str, &str); 49] = [
    ("meter", "m"),
    ("metre", "m"),
    ("kilometer", "km"),
    ("kilometre", "km"),
    ("mile", "mi"),
    ("yard", "yd"),
    ("foot", "ft"),
    ("feet", "ft"),
    ("inch", "in"),
    ("inches", "in"),
    ("kilo", "kg"),
    ("kilogram", "kg"),
    ("gram", "g"),
    ("tonne", "t"),
    ("pound", "lb"),
    ("ounce", "oz"),
    ("liter", "l"),
    ("litre", "l"),
    ("gallon", "gal"),
    ("pint", "pt"),
    ("second", "s"),
    ("sec", "s"),
    ("minute", "min"),
    ("hour", "h"),
    ("hr", "h"),
    ("day", "d"),
    ("week", "wk"),
    ("year", "yr"),
    ("byte", "b"),
    ("kph", "km/h"),
    ("kmh", "km/h"),
    ("knot", "kn"),
    ("celsius", "c"),
    ("fahrenheit", "f"),
    ("kelvin", "k"),
    ("°c", "c"),
    ("°f", "f"),
    ("µm", "um"),
    ("micrometer", "um"),
    ("stone", "st"),
    ("m²", "m2"),
    ("km²", "km2"),
    ("m³", "m3"),
    ("joule", "j"),
    ("calorie", "cal"),
    ("watt", "w"),
    ("horsepower", "hp"),
    ("degree", "deg"),
    ("radian", "rad"),
];

/// Which kind of unit, its name, and how many of the first of its kind it is.
fn unit(name: &str) -> Option<(usize, &'static str, f64)> {
    let name = ALSO.iter().find(|a| a.0 == name).map_or(name, |a| a.1);
    let own = UNITS.iter().enumerate().find_map(|(i, all)| all.iter().find(|u| u.0 == name).map(|u| (i, u.0, u.1)));
    // Miles, hours.
    own.or_else(|| name.strip_suffix('s').filter(|n| n.len() > 1).and_then(unit))
}

fn convert(text: &str) -> Option<String> {
    let (from, to) = [" in ", " to ", " as "].iter().find_map(|w| text.rsplit_once(w))?;
    let start = from.find(|c: char| c.is_alphabetic() || c == '°')?;
    let n: f64 = from[..start].trim().replace(',', ".").parse().ok()?;
    let ((kind, a, by), (other, b, per)) = (unit(from[start..].trim())?, unit(to.trim())?);
    if kind != other {
        return None;
    }
    if a.len() == 1 && "cfk".contains(a) && kind == UNITS.len() - 1 {
        let celsius = match a {
            "f" => (n - 32.0) / 1.8,
            "k" => n - 273.15,
            _ => n,
        };
        return Some(match b {
            "f" => format!("{} °F", number(celsius * 1.8 + 32.0)),
            "k" => format!("{} K", number(celsius + 273.15)),
            _ => format!("{} °C", number(celsius)),
        });
    }
    // (As exact as anybody wants to know.)
    let n = n * by / per;
    let digits = if n == 0.0 { 0 } else { (6 - n.abs().log10().floor() as i32).max(0) };
    let round = 10f64.powi(digits.min(12));
    Some(format!("{} {b}", number((n * round).round() / round)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_out() {
        for (typed, want) in [
            ("1+2*3", "7"),
            ("(1 + 2) * 3 =", "9"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("0.1 + 0.2", "0.3"),
            ("1,5 * 2", "3"),
            ("10/4", "2.5"),
            ("20% of 80", "16"),
            ("80 + 10%", "88"),
            ("80 - 25%", "60"),
            ("50%", "0.5"),
            ("7 mod 3", "1"),
            ("sqrt(16) + abs(-1", "5"),
            ("2 * pi", "6.283185307"),
            ("1/3", "0.3333333333"),
            ("1000000 * 1000000", "1000000000000"),
            ("2^100", "1.267651e30"),
            ("3 x 4", "12"),
        ] {
            assert_eq!(answer(typed).as_deref(), Some(want), "{typed}");
        }
    }

    #[test]
    fn is_no_calculation() {
        for typed in ["", "5", "-5", "firefox", "e", "pi", "x", "1/0", "2 +", "3d printer", "(", "7-zip", "2048", "of"]
        {
            assert_eq!(answer(typed), None, "{typed}");
        }
    }

    #[test]
    fn units() {
        for (typed, want) in [
            ("5 km in mi", "3.106856 mi"),
            ("20c to f", "68 °F"),
            ("68 °f in celsius", "20 °C"),
            ("1 gib in mb", "1073.742 mb"),
            ("100 mph to km/h", "160.9344 km/h"),
            ("2 hours in minutes", "120 min"),
            ("12 inches in cm", "30.48 cm"),
            ("1 mbit in kb", "125 kb"),
            ("10 inch in cm", "25.4 cm"),
            ("2000 kcal in kj", "8368 kj"),
            ("2 kwh in mj", "7.2 mj"),
            ("2.5 bar in psi", "36.25943 psi"),
            ("180 degrees in rad", "3.141593 rad"),
            ("11 stone in kg", "69.85322 kg"),
        ] {
            assert_eq!(answer(typed).as_deref(), Some(want), "{typed}");
        }
        assert_eq!((answer("5 km in kg"), answer("5 km in"), answer("log in to")), (None, None, None));
    }
}
