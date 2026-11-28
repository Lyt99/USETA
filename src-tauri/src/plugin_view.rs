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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskForm {
    pub id: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub submit_label: Option<String>,
    #[serde(default)]
    pub defaults: TaskFormDefaults,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskFormDefaults {
    pub description: String,
    pub project: String,
    pub list_id: Option<String>,
    pub due_at: Option<String>,
    pub custom_fields: serde_json::Map<String, serde_json::Value>,
}


#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Node {
    Text { text: String },
    Group { title: String, children: Vec<Node> },
    Row { children: Vec<Node> },
    Grid { columns: u8, children: Vec<Node> },
    Task { task_id: String },
    TaskForm(TaskForm),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginView {
    pub plugin_id: String,
    pub label: String,
    pub root: Node,
}
impl Node {
    pub fn find_form(&self, id: &str) -> Option<&TaskForm> {
        match self {
            Node::TaskForm(form) if form.id == id => Some(form),
            Node::Group { children, .. } | Node::Row { children } | Node::Grid { children, .. } =>
                children.iter().find_map(|child| child.find_form(id)),
            _ => None,
        }
    }

    pub fn has_form(&self) -> bool {
        match self {
            Node::TaskForm(_) => true,
            Node::Group { children, .. } | Node::Row { children } | Node::Grid { children, .. } =>
                children.iter().any(Node::has_form),
            _ => false,
        }
    }
}


impl RequestedView {
    pub fn validate(self, plugin_id: String, task_ids: &HashSet<&str>) -> Result<PluginView, String> {
        if self.label.trim().is_empty() || self.label.len() > 80 { return Err("视图名称不能为空或超过 80 字节".into()); }
        let mut count = 0;
        let mut form_ids = HashSet::new();
        validate_node(&self.root, task_ids, 0, &mut count, &mut form_ids)?;
        Ok(PluginView { plugin_id, label: self.label, root: self.root })
    }
}

fn validate_node<'a>(node: &'a Node, task_ids: &HashSet<&str>, depth: usize, count: &mut usize, form_ids: &mut HashSet<&'a str>) -> Result<(), String> {
    *count += 1;
    if depth > 12 || *count > 500 { return Err("视图嵌套或元素数量超出限制".into()); }
    match node {
        Node::Text { text } if text.len() > 1024 => return Err("视图文本超出长度限制".into()),
        Node::Group { title, .. } if title.len() > 160 => return Err("视图分组标题超出长度限制".into()),
        Node::Grid { columns, .. } if !(1..=4).contains(columns) => return Err("视图网格列数必须为 1 至 4".into()),
        Node::Task { task_id } if !task_ids.contains(task_id.as_str()) => return Err("视图引用了未知任务".into()),
        Node::TaskForm(form) => {
            if form.id.is_empty() || form.id.len() > 64 ||
                !form.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') ||
                !form_ids.insert(&form.id) {
                return Err("表单 ID 无效或重复".into());
            }
            let defaults = &form.defaults;
            if form.placeholder.as_ref().is_some_and(|s| s.len() > 160) ||
                form.submit_label.as_ref().is_some_and(|s| s.len() > 80) ||
                defaults.description.len() > 8192 || defaults.project.len() > 256 ||
                defaults.list_id.as_ref().is_some_and(|s| s.len() > 128) ||
                defaults.due_at.as_ref().is_some_and(|s| s.len() > 64) ||
                defaults.custom_fields.len() > 32 ||
                defaults.custom_fields.iter().any(|(key, value)| {
                    key.len() > 128 || match value {
                        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => false,
                        serde_json::Value::String(s) => s.len() > 4096,
                        _ => true,
                    }
                }) {
                return Err("表单字段无效或超出长度限制".into());
            }
        }
        _ => {}
    }
    match node {
        Node::Group { children, .. } | Node::Row { children } | Node::Grid { children, .. } => {
            for child in children { validate_node(child, task_ids, depth + 1, count, form_ids)?; }
        }
        Node::Text { .. } | Node::Task { .. } | Node::TaskForm(_) => {}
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

    #[test]
    fn nested_form_is_normalized_and_found() {
        let view: RequestedView = serde_json::from_value(json!({
            "label":"Forms", "root":{"type":"group","title":"Tasks","children":[
                {"type":"row","children":[{"type":"taskForm","id":"quick-add",
                    "placeholder":"添加临时事项","submitLabel":"添加",
                    "defaults":{"customFields":{"kind":"临时","count":2,"enabled":true,"empty":null}}}]}
            ]}
        })).unwrap();
        let view = view.validate("plugin".into(), &HashSet::new()).unwrap();
        assert!(view.root.has_form());
        let form = view.root.find_form("quick-add").unwrap();
        assert_eq!(form.defaults.description, "");
        let today: RequestedView = serde_json::from_value(json!({
            "label":"Today","root":{"type":"taskForm","id":"today","defaults":{"dueAt":"today"}}
        })).unwrap();
        assert!(today.validate("plugin".into(), &HashSet::new()).is_ok());
        assert!(view.root.find_form("missing").is_none());
        assert_eq!(serde_json::to_value(&view.root).unwrap()["children"][0]["children"][0], json!({
            "type":"taskForm","id":"quick-add","placeholder":"添加临时事项","submitLabel":"添加",
            "defaults":{"description":"","project":"","listId":null,"dueAt":null,
                "customFields":{"kind":"临时","count":2,"enabled":true,"empty":null}}
        }));
        let old: RequestedView = serde_json::from_value(json!({"label":"Old","root":{"type":"text","text":"hello"}})).unwrap();
        assert!(!old.root.has_form());
        assert!(old.validate("plugin".into(), &HashSet::new()).is_ok());
    }

    #[test]
    fn rejects_invalid_forms_and_unknown_properties() {
        let valid = |root| {
            serde_json::from_value::<RequestedView>(json!({"label":"Forms","root":root}))
                .and_then(|view| view.validate("plugin".into(), &HashSet::new()).map_err(serde::de::Error::custom))
                .is_ok()
        };
        for id in ["", "../evil", "<script>", "空", "a b", &"a".repeat(65)] {
            assert!(!valid(json!({"type":"taskForm","id":id})), "{id}");
        }
        assert!(!valid(json!({"type":"row","children":[
            {"type":"taskForm","id":"same"},{"type":"group","title":"","children":[{"type":"taskForm","id":"same"}]}
        ]})));
        for form in [
            json!({"type":"taskForm","id":"x","placeholder":"x".repeat(161)}),
            json!({"type":"taskForm","id":"x","submitLabel":"x".repeat(81)}),
            json!({"type":"taskForm","id":"x","defaults":{"description":"x".repeat(8193)}}),
            json!({"type":"taskForm","id":"x","defaults":{"project":"x".repeat(257)}}),
            json!({"type":"taskForm","id":"x","defaults":{"listId":"x".repeat(129)}}),
            json!({"type":"taskForm","id":"x","defaults":{"dueAt":"x".repeat(65)}}),
            json!({"type":"taskForm","id":"x","defaults":{"customFields":{("x".repeat(129)):true}}}),
            json!({"type":"taskForm","id":"x","defaults":{"customFields":{"key":"x".repeat(4097)}}}),
            json!({"type":"taskForm","id":"x","defaults":{"customFields":{"key":[]}}}),
            json!({"type":"taskForm","id":"x","defaults":{"customFields":{"key":{}}}}),
            json!({"type":"taskForm","id":"x","onclick":"evil()"}),
            json!({"type":"taskForm","id":"x","defaults":{"html":"<script>"}}),
        ] {
            assert!(!valid(form));
        }
        let fields: serde_json::Map<String, serde_json::Value> = (0..33).map(|i| (i.to_string(), json!(true))).collect();
        assert!(!valid(json!({"type":"taskForm","id":"x","defaults":{"customFields":fields}})));
    }
}
