//! RFC 6902 subset: `add`, `replace`, `remove` on JSON Pointers, plus a `diff` that produces them.
//! Arrays are replaced as a whole by `diff`; `apply` still understands array indexes and `-`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Add,
    Replace,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PatchOp {
    pub op: Op,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

impl PatchOp {
    pub fn replace(path: impl Into<String>, value: Value) -> Self {
        Self {
            op: Op::Replace,
            path: path.into(),
            value: Some(value),
        }
    }
    pub fn add(path: impl Into<String>, value: Value) -> Self {
        Self {
            op: Op::Add,
            path: path.into(),
            value: Some(value),
        }
    }
    pub fn remove(path: impl Into<String>) -> Self {
        Self {
            op: Op::Remove,
            path: path.into(),
            value: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PatchError {
    #[error("patch path {0:?} does not resolve")]
    Path(String),
    #[error("patch needs a value for {0:?}")]
    MissingValue(String),
    #[error("patched state no longer fits the schema: {0}")]
    Schema(String),
}

fn unescape(t: &str) -> String {
    t.replace("~1", "/").replace("~0", "~")
}

fn escape(t: &str) -> String {
    t.replace('~', "~0").replace('/', "~1")
}

fn tokens(path: &str) -> Result<Vec<String>, PatchError> {
    if path.is_empty() {
        return Ok(vec![]);
    }
    if !path.starts_with('/') {
        return Err(PatchError::Path(path.to_string()));
    }
    Ok(path[1..].split('/').map(unescape).collect())
}

/// Apply operations in order. On error the document may be partly patched; callers that need atomicity
/// patch a clone.
pub fn apply(doc: &mut Value, ops: &[PatchOp]) -> Result<(), PatchError> {
    for op in ops {
        apply_one(doc, op)?;
    }
    Ok(())
}

fn apply_one(doc: &mut Value, op: &PatchOp) -> Result<(), PatchError> {
    let toks = tokens(&op.path)?;
    let bad = || PatchError::Path(op.path.clone());
    let Some((last, parents)) = toks.split_last() else {
        // whole-document replace
        return match (&op.op, &op.value) {
            (Op::Replace | Op::Add, Some(v)) => {
                *doc = v.clone();
                Ok(())
            }
            (Op::Remove, _) => Err(bad()),
            _ => Err(PatchError::MissingValue(op.path.clone())),
        };
    };
    let mut cur = &mut *doc;
    for t in parents {
        cur = match cur {
            Value::Object(m) => m.get_mut(t).ok_or_else(bad)?,
            Value::Array(a) => {
                let i: usize = t.parse().map_err(|_| bad())?;
                a.get_mut(i).ok_or_else(bad)?
            }
            _ => return Err(bad()),
        };
    }
    let value = || {
        op.value
            .clone()
            .ok_or_else(|| PatchError::MissingValue(op.path.clone()))
    };
    match cur {
        Value::Object(m) => match op.op {
            Op::Add => {
                m.insert(last.clone(), value()?);
            }
            Op::Replace => {
                if !m.contains_key(last) {
                    return Err(bad());
                }
                m.insert(last.clone(), value()?);
            }
            Op::Remove => {
                m.remove(last).ok_or_else(bad)?;
            }
        },
        Value::Array(a) => match op.op {
            Op::Add => {
                if last == "-" {
                    a.push(value()?);
                } else {
                    let i: usize = last.parse().map_err(|_| bad())?;
                    if i > a.len() {
                        return Err(bad());
                    }
                    a.insert(i, value()?);
                }
            }
            Op::Replace => {
                let i: usize = last.parse().map_err(|_| bad())?;
                *a.get_mut(i).ok_or_else(bad)? = value()?;
            }
            Op::Remove => {
                let i: usize = last.parse().map_err(|_| bad())?;
                if i >= a.len() {
                    return Err(bad());
                }
                a.remove(i);
            }
        },
        _ => return Err(bad()),
    }
    Ok(())
}

/// Operations that turn `old` into `new`. Objects are compared key by key; any other difference
/// (including arrays) is one `replace` of that subtree.
pub fn diff(old: &Value, new: &Value) -> Vec<PatchOp> {
    let mut out = Vec::new();
    diff_into(old, new, "", &mut out);
    out
}

fn diff_into(old: &Value, new: &Value, path: &str, out: &mut Vec<PatchOp>) {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            for k in a.keys().filter(|k| !b.contains_key(*k)) {
                out.push(PatchOp::remove(format!("{path}/{}", escape(k))));
            }
            for (k, nv) in b {
                let p = format!("{path}/{}", escape(k));
                match a.get(k) {
                    None => out.push(PatchOp::add(p, nv.clone())),
                    Some(ov) => diff_into(ov, nv, &p, out),
                }
            }
        }
        _ if old != new => out.push(PatchOp::replace(path, new.clone())),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round(a: Value, b: Value) {
        let ops = diff(&a, &b);
        let mut x = a.clone();
        apply(&mut x, &ops).unwrap();
        assert_eq!(x, b, "ops: {ops:?}");
    }

    #[test]
    fn diff_then_apply_reaches_the_target() {
        round(
            json!({"a": 1, "b": {"c": [1, 2], "d": "x"}}),
            json!({"a": 2, "b": {"c": [1, 2, 3], "e": true}}),
        );
        round(json!({"a": {"b": {"c": 1}}}), json!({"a": {}}));
        round(
            json!({"a/b": 1, "m~n": 2}),
            json!({"a/b": 5, "m~n": 2, "z": null}),
        );
        round(json!({"x": 1}), json!({"x": 1}));
    }

    #[test]
    fn no_change_means_no_ops() {
        assert!(diff(&json!({"a": [1, {"b": 2}]}), &json!({"a": [1, {"b": 2}]})).is_empty());
    }

    #[test]
    fn replace_needs_an_existing_key_and_remove_too() {
        let mut d = json!({"a": 1});
        assert!(apply(&mut d, &[PatchOp::replace("/b", json!(2))]).is_err());
        assert!(apply(&mut d, &[PatchOp::remove("/b")]).is_err());
        apply(&mut d, &[PatchOp::add("/b", json!(2))]).unwrap();
        assert_eq!(d, json!({"a": 1, "b": 2}));
    }

    #[test]
    fn arrays_support_index_insert_and_append() {
        let mut d = json!({"l": [1, 3]});
        apply(
            &mut d,
            &[
                PatchOp::add("/l/1", json!(2)),
                PatchOp::add("/l/-", json!(4)),
            ],
        )
        .unwrap();
        assert_eq!(d, json!({"l": [1, 2, 3, 4]}));
        apply(
            &mut d,
            &[PatchOp::remove("/l/0"), PatchOp::replace("/l/0", json!(9))],
        )
        .unwrap();
        assert_eq!(d, json!({"l": [9, 3, 4]}));
        assert!(apply(&mut d, &[PatchOp::add("/l/9", json!(0))]).is_err());
    }

    #[test]
    fn pointers_are_escaped() {
        let ops = diff(&json!({"a/b": 1}), &json!({"a/b": 2}));
        assert_eq!(ops, vec![PatchOp::replace("/a~1b", json!(2))]);
    }

    #[test]
    fn wire_format_matches_rfc_6902() {
        let ops = vec![
            PatchOp::replace("/stream/fps", json!(29.7)),
            PatchOp::remove("/x"),
        ];
        assert_eq!(
            serde_json::to_string(&ops).unwrap(),
            r#"[{"op":"replace","path":"/stream/fps","value":29.7},{"op":"remove","path":"/x"}]"#
        );
    }

    #[test]
    fn typed_state_patches_reach_typed_fields() {
        let mut s = crate::state::EngineState::config_defaults();
        s.apply_patch(&[PatchOp::replace("/video/mirror", json!(false))])
            .unwrap();
        assert!(!s.video.mirror);
        assert!(s
            .apply_patch(&[PatchOp::replace("/video/mirror", json!("no"))])
            .is_err());
    }
}
