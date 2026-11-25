//! Declarative views: plugin output is data, never executable WebView content.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginOutput {
    pub order: Vec<String>,
    #[serde(default)]
    pub view: Option<RequestedView>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedView {
    pub label: String,
    pub root: Node,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Node {
    Text { text: String },
    Group { title: String, children: Vec<Node> },
    Row { children: Vec<Node> },
    Grid { columns: u8, children: Vec<Node> },
    Task { task_id: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginView {
    pub plugin_id: String,
    pub label: String,
    pub root: Node,
}

impl RequestedView {
    pub fn validate(self, plugin_id: String, task_ids: &HashSet<&str>) -> Result<PluginView, String> {
        if self.label.trim().is_empty() || self.label.len() > 80 { return Err("视图名称不能为空或超过 80 字节".into()); }
        let mut count = 0;
        validate_node(&self.root, task_ids, 0, &mut count)?;
        Ok(PluginView { plugin_id, label: self.label, root: self.root })
    }
}

fn validate_node(node: &Node, task_ids: &HashSet<&str>, depth: usize, count: &mut usize) -> Result<(), String> {
    *count += 1;
    if depth > 12 || *count > 500 { return Err("视图嵌套或元素数量超出限制".into()); }
    match node {
        Node::Text { text } if text.len() > 1024 => return Err("视图文本超出长度限制".into()),
        Node::Group { title, .. } if title.len() > 160 => return Err("视图分组标题超出长度限制".into()),
        Node::Grid { columns, .. } if !(1..=4).contains(columns) => return Err("视图网格列数必须为 1 至 4".into()),
        Node::Task { task_id } if !task_ids.contains(task_id.as_str()) => return Err("视图引用了未知任务".into()),
        _ => {}
    }
    match node {
        Node::Group { children, .. } | Node::Row { children } | Node::Grid { children, .. } => {
            for child in children { validate_node(child, task_ids, depth + 1, count)?; }
        }
        Node::Text { .. } | Node::Task { .. } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_untrusted_view_references_and_unbounded_trees() {
        let ids = HashSet::from(["real"]);
        let parse = |value| serde_json::from_value::<RequestedView>(value).unwrap();
        let valid = parse(json!({"label":"Timeline","root":{"type":"grid","columns":2,"children":[{"type":"task","taskId":"real"}]}}));
        assert!(valid.validate("plugin".into(), &ids).is_ok());
        let missing = parse(json!({"label":"Bad","root":{"type":"task","taskId":"unknown"}}));
        assert!(missing.validate("plugin".into(), &ids).is_err());
        let invalid_columns = parse(json!({"label":"Bad","root":{"type":"grid","columns":9,"children":[]}}));
        assert!(invalid_columns.validate("plugin".into(), &ids).is_err());
        let huge = parse(json!({"label":"Bad","root":{"type":"row","children":vec![json!({"type":"text","text":"x"}); 501]}}));
        assert!(huge.validate("plugin".into(), &ids).is_err());
        assert!(serde_json::from_value::<RequestedView>(json!({"label":"Bad","root":{"type":"script","source":"alert(1)"}})).is_err());
    }
}
