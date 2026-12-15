use crate::index::{argument, command_end, math_end};
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Serialize)]
pub struct Risk {
    category: &'static str,
    before: Vec<String>,
    after: Vec<String>,
}
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?(?:\\%|%)?").unwrap()
});
fn protected(s: &str) -> [Vec<String>; 3] {
    let numbers = NUMBERS.find_iter(s).map(|m| m.as_str().into()).collect();
    let mut refs = Vec::new();
    let mut math = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let start = i;
        if let Some(end) = math_end(s, i) {
            math.push(s[i..end].into());
            i = end;
            continue;
        }
        if s.as_bytes()[i] == b'%' {
            i += s[i..].find('\n').unwrap_or(s.len() - i);
            continue;
        }
        if s.as_bytes()[i] != b'\\' {
            i += s[i..].chars().next().unwrap().len_utf8();
            continue;
        }
        i = command_end(s.as_bytes(), i);
        let command = &s[start + 1..i];
        if command.starts_with("cite")
            || matches!(command, "label" | "ref" | "eqref" | "pageref" | "autoref")
        {
            if s.as_bytes().get(i) == Some(&b'*') {
                i += 1
            }
            while let Some((_, end)) = argument(s, i, b'[', b']') {
                i = end + 1;
            }
            if let Some((_, end)) = argument(s, i, b'{', b'}') {
                i = end + 1;
            }
            refs.push(s[start..i].into());
        } else if command == "begin" {
            if let Some((a, b)) = argument(s, i, b'{', b'}') {
                let env = &s[a..b];
                if matches!(
                    env.trim_end_matches('*'),
                    "equation" | "align" | "gather" | "multline" | "displaymath" | "math"
                ) {
                    let close = format!("\\end{{{env}}}");
                    i = s[b + 1..]
                        .find(&close)
                        .map_or(s.len(), |n| b + 1 + n + close.len());
                    math.push(s[start..i].into());
                }
            }
        }
    }
    [numbers, refs, math]
}

pub fn compare(old: &str, new: &str) -> Vec<Risk> {
    let mut risks = Vec::new();
    for (category, (before, after)) in ["数值或百分比", "引用、交叉引用或标签", "数学公式"]
        .into_iter()
        .zip(protected(old).into_iter().zip(protected(new)))
    {
        if before != after {
            risks.push(Risk {
                category,
                before,
                after,
            })
        }
    }
    risks
}
