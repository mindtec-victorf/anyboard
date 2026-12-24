//! `Spent`: time spent on a card against its estimate, in seconds: what was measured, what was typed (the `spent` field included) and the estimate, None when the card has none that reads as a length.

use crate::card::hours;
use crate::dom::{el, El};
use crate::i18n::{t, tf};
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spent {
    pub measured: f64,
    pub typed: f64,
    pub est: Option<f64>,
}

impl Spent {
    /// Reads the time of card view `c`, on the board or open.
    pub fn of(c: &Value) -> Spent {
        let time = get(c, "time");
        let loose = hours(&s(c, "spent")).unwrap_or(0.0) * 3600.0;
        Spent { measured: n(time, "measured").unwrap_or(0.0), typed: n(time, "typed").unwrap_or(0.0) + loose, est: hours(&s(c, "estimate")).map(|h| h * 3600.0).filter(|e| *e > 0.0) }
    }

    /// Returns the measured and the typed time together.
    pub fn total(&self) -> f64 {
        self.measured + self.typed
    }

    /// Returns how much of the estimate was spent, in whole percent; 0 without an estimate.
    pub fn pct(&self) -> i64 {
        self.est.map_or(0, |e| (self.total() / e * 100.0).round() as i64)
    }

    /// Returns the class that colors the time: `over` past 100 %, `near` from 80 %, else none.
    pub fn level(&self) -> &'static str {
        match self.pct() {
            p if p > 100 => "over",
            p if p >= 80 => "near",
            _ => "",
        }
    }

    /// Returns the widths, in percent, of the measured and the typed part of the bar; past the estimate the two share the full bar.
    fn widths(&self) -> (f64, f64) {
        let whole = self.est.unwrap_or(0.0).max(self.total());
        if whole == 0.0 { (0.0, 0.0) } else { (self.measured / whole * 100.0, self.typed / whole * 100.0) }
    }

    /// Returns the bar: the measured part solid, then the typed part hatched.
    pub fn bar(&self) -> El {
        let (m, ty) = self.widths();
        el("div.tbar").c(el("b").style(format!("width:{m:.1}%"))).c(el("b.ty").style(format!("width:{ty:.1}%")))
    }
}

/// Returns `secs` seconds as a short length: `6h40`, `2h`, `50min`, `0h`.
pub fn short(secs: f64) -> String {
    let m = (secs / 60.0).round() as i64;
    match (m / 60, m % 60) {
        (0, 0) => "0h".into(),
        (0, m) => format!("{m}min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}"),
    }
}

/// Returns, for a card with an estimate or with time spent, the line at the bottom of its board card: the bar (with an estimate, see `Spent::bar`) and the total against the estimate as the person wrote it, or the total "without an estimate"; its tooltip splits measured and typed time.
pub fn line(c: &Value) -> Option<El> {
    let sp = Spent::of(c);
    let est = s(c, "estimate");
    if est.is_empty() && sp.total() < 60.0 {
        return None;
    }
    let total = short(sp.total());
    let label = if est.is_empty() {
        format!("{total} {}", t("time.no_est"))
    } else if sp.total() < 60.0 {
        tf("time.bar_none", &[("est", &est)])
    } else {
        tf("time.bar", &[("spent", &total), ("est", &est), ("pct", &sp.pct())])
    };
    let mut rows: Vec<Value> = [("me", sp.measured, "time.measured"), ("ty", sp.typed, "time.typed")]
        .into_iter()
        .filter(|(_, v, _)| *v >= 60.0)
        .map(|(k, v, text)| json!({"key": k, "b": short(v), "t": t(text)}))
        .collect();
    rows.push(json!({"t": label}));
    let of = if est.is_empty() { t("time.no_est") } else { tf("time.of", &[("est", &est)]) };
    let line = el("div.tline").cls(sp.level()).a("role", "img").a("aria-label", &label).c(sp.est.map(|_| sp.bar())).c(el("span").c(el("b.nt").c(total)).c(" ").c(of));
    Some(crate::card::tipped(line, rows))
}

/// Returns the {measured, typed} seconds of the time lines `times` of an open card, leaving out the ones that do not count; a corrected line counts as typed.
pub fn sum(times: &[Value]) -> (f64, f64) {
    times.iter().filter(|l| !has(l, "off")).fold((0.0, 0.0), |(m, ty), l| {
        let v = n(l, "seconds").unwrap_or(0.0);
        if s(l, "how") == "measured" { (m + v, ty) } else { (m, ty + v) }
    })
}

/// Applies the time op `op` (`type_time`, `fix_time` or `use_time`) to the time lines of the open card `d` and sets its `time` total to match, as the server will.
pub fn apply(d: &mut Value, op: &Value) {
    let mut l = arr(d, "times").to_vec();
    let secs = n(op, "seconds");
    let same = |x: &Value, source: &str| s(x, "source") == source && s(x, "id") == s(op, "id");
    match s(op, "op").as_str() {
        "type_time" => {
            let row = json!({"source": "typed", "id": s(op, "id"), "day": s(op, "day"), "seconds": get(op, "seconds"), "how": "typed", "by": "human", "note": get(op, "note")});
            let at = l.iter().position(|x| has(op, "id") && same(x, "typed"));
            match at {
                Some(i) if secs == Some(0.0) => {
                    l.remove(i);
                }
                Some(i) => l[i] = row,
                None => l.push(row),
            }
        }
        "fix_time" => {
            for x in l.iter_mut().filter(|x| same(x, &s(op, "source"))) {
                let was = if x.get("was").is_some() { x["was"].clone() } else { x["seconds"].clone() };
                x["seconds"] = if secs.is_some() { get(op, "seconds").clone() } else { was.clone() };
                x["how"] = json!(if secs.is_some() { "corrected" } else { "measured" });
                x["note"] = get(op, "note").clone();
                if secs.is_some() {
                    x["was"] = was;
                    x["by"] = json!("human");
                } else if let Some(o) = x.as_object_mut() {
                    o.remove("was");
                }
            }
        }
        "use_time" => {
            for x in l.iter_mut().filter(|x| s(x, "day") == s(op, "day") && s(x, "how") != "typed") {
                let off = s(x, "source") != s(op, "source");
                if let Some(o) = x.as_object_mut() {
                    o.remove("off");
                    if off {
                        o.insert("off".into(), json!(true));
                    }
                }
            }
        }
        _ => return,
    }
    l.sort_by_key(|x| std::cmp::Reverse(s(x, "day")));
    let (m, ty) = sum(&l);
    d["time"] = json!({"measured": m, "typed": ty});
    d["times"] = Value::Array(l);
}

#[cfg(test)]
mod tests {
    use super::{apply, short, Spent};
    use serde_json::json;

    #[test]
    fn the_board_and_the_open_card_add_up_the_same_parts() {
        let sp = Spent::of(&json!({"estimate": "10h", "spent": "1h", "time": {"measured": 15000, "typed": 5400}}));
        assert_eq!((sp.measured, sp.typed, short(sp.total()), sp.pct(), sp.level()), (15000.0, 9000.0, "6h40".to_string(), 67, ""));
        assert_eq!(Spent::of(&json!({"estimate": "2h", "spent": "2h40"})).level(), "over");
        assert_eq!(Spent::of(&json!({"spent": "1h20"})).est, None);
    }

    #[test]
    fn lengths_are_short() {
        assert_eq!([0.0, 3000.0, 7200.0, 3900.0].map(short), ["0h", "50min", "2h", "1h05"]);
    }

    #[test]
    fn time_ops_show_before_the_server_answers() {
        let mut d = json!({"times": [
            {"source": "tracker", "id": "1", "day": "2026-12-21", "seconds": 7200, "how": "measured"},
            {"source": "agents", "id": "2026-12-21", "day": "2026-12-21", "seconds": 3600, "how": "measured", "off": true}]});
        apply(&mut d, &json!({"op": "use_time", "day": "2026-12-21", "source": "agents"}));
        assert_eq!(d["time"]["measured"], 3600.0);
        apply(&mut d, &json!({"op": "fix_time", "source": "agents", "id": "2026-12-21", "seconds": 1800, "note": "idle"}));
        assert_eq!((&d["time"]["measured"], &d["time"]["typed"], &d["times"][1]["was"]), (&json!(0.0), &json!(1800.0), &json!(3600)));
        apply(&mut d, &json!({"op": "fix_time", "source": "agents", "id": "2026-12-21", "seconds": null}));
        assert_eq!((&d["time"]["measured"], d["times"][1].get("was")), (&json!(3600.0), None));
        apply(&mut d, &json!({"op": "type_time", "day": "2026-12-22", "seconds": 600}));
        assert_eq!((&d["time"]["typed"], &d["times"][0]["day"]), (&json!(600.0), &json!("2026-12-22")));
    }
}
