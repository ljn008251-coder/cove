use super::*;
const BYTES: usize = 24 * 1024;
const MESSAGES: usize = 36;
#[derive(Default)]
pub struct Pages {
    pub docs: Vec<V>,
    pub at: usize,
    pub source: Option<usize>,
}
impl Pages {
    pub fn new(mut doc: V, i: usize, anchor: Option<(usize, usize)>) -> Self {
        let mut pages = Self {
            source: Some(i),
            ..Default::default()
        };
        let mut batch = Vec::new();
        let mut bytes = 0;
        if let Some(messages) = doc["messages"].as_array_mut() {
            for (index, mut message) in messages.drain(..).enumerate() {
                let target = anchor
                    .filter(|&(j, _)| index == j)
                    .map(|(_, offset)| offset);
                // A page only needs display fields. Do not retain command logs and model accounting.
                if let Some(map) = message.as_object_mut() {
                    map.retain(|k, _| {
                        matches!(
                            k.as_str(),
                            "text" | "is_user" | "tools" | "work_duration" | "_attachment"
                        )
                    });
                }
                if let Some(tools) = message.get_mut("tools").and_then(V::as_array_mut) {
                    for t in tools {
                        if let Some(m) = t.as_object_mut() {
                            m.retain(|k, _| {
                                matches!(k.as_str(), "text_offset" | "failed" | "kind")
                            });
                        }
                    }
                }
                let len = s(&message, "text").len();
                if !batch.is_empty() && (bytes + len > BYTES || batch.len() >= MESSAGES) {
                    pages.push(std::mem::take(&mut batch));
                    bytes = 0;
                }
                if len <= BYTES {
                    if target.is_some() {
                        pages.at = pages.docs.len();
                    }
                    bytes += len;
                    batch.push(message);
                    continue;
                }
                let Some(V::String(text)) = message.get_mut("text").map(V::take) else {
                    continue;
                };
                let tools = message.get_mut("tools").map(V::take).unwrap_or_default();
                let mut start = 0;
                while start < text.len() {
                    let end = start + cut(&text[start..]);
                    if target.is_some_and(|at| (start..end).contains(&at)) {
                        pages.at = pages.docs.len();
                    }
                    let mut part = message.clone();
                    part["text"] = V::String(text[start..end].into());
                    if start > 0 {
                        if let Some(m) = part.as_object_mut() {
                            m.remove("work_duration");
                            m.remove("_attachment");
                        }
                    }
                    if let Some(ts) = tools.as_array() {
                        part["tools"] = V::Array(
                            ts.iter()
                                .filter_map(|t| {
                                    let n = t["text_offset"].as_u64().unwrap_or(0) as usize;
                                    if n < start || n >= end && end != text.len() {
                                        return None;
                                    }
                                    let mut v = t.clone();
                                    if v.is_object() {
                                        v["text_offset"] = (n - start).into();
                                    }
                                    Some(v)
                                })
                                .collect(),
                        );
                    }
                    pages.push(vec![part]);
                    start = end;
                }
            }
        }
        if !batch.is_empty() || pages.docs.is_empty() {
            pages.push(batch)
        }
        pages
    }
    fn push(&mut self, batch: Vec<V>) {
        let mut v = V::Null;
        v["messages"] = V::Array(batch);
        self.docs.push(v);
    }
}
// Prefer paragraph boundaries outside fences. Never cut a UTF-8 code point.
fn cut(text: &str) -> usize {
    if text.len() <= BYTES {
        return text.len();
    }
    let mut bound = BYTES;
    while !text.is_char_boundary(bound) {
        bound -= 1
    }
    let mut fence = None;
    let mut pos = 0;
    let mut para = 0;
    let mut line = 0;
    for s in text[..bound].split_inclusive('\n') {
        if !s.ends_with('\n') {
            break;
        }
        pos += s.len();
        let t = s.trim();
        for mark in ["~~~", "```"] {
            if t.starts_with(mark) {
                if fence == Some(mark) {
                    fence = None;
                } else if fence.is_none() {
                    fence = Some(mark);
                }
                break;
            }
        }
        if fence.is_none() {
            line = pos;
            if t.is_empty() {
                para = pos
            }
        }
    }
    if para > bound / 3 {
        para
    } else if line > 0 {
        line
    } else {
        bound
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unicode_and_offsets() {
        let long = "标题🙂\n\n".repeat(12500);
        let p = Pages::new(
            serde_json::json!({"messages":[{"text":long,"tools":[{"kind":"command","text_offset":40000}]}]}),
            0,
            Some((0, 40000)),
        );
        assert!(p.docs.len() > 2);
        assert_eq!(p.at, 1);
        let mut joined = String::new();
        let mut offsets = vec![];
        for d in p.docs {
            let m = &d["messages"][0];
            if let Some(ts) = m["tools"].as_array() {
                for t in ts {
                    offsets.push(joined.len() + t["text_offset"].as_u64().unwrap() as usize);
                }
            }
            joined.push_str(s(m, "text"));
        }
        assert_eq!(joined, long);
        assert_eq!(offsets, [40000]);
    }
}
