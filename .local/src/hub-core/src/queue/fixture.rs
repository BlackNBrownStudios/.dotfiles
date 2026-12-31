//! The one queue item builder for this crate's tests: `item(slug, state)` and a setter per field a
//! test sets, `task(slug, state, project)` for the common project-and-task shape, or `parsed(line)` for an item read through `parse` as agent-queue prints it. A test
//! module builds its items here, never with a private `item()` of its own.

use super::{parse, Item, State};
use serde_json::Value;

/// An item with only its slug and state set; every other field is the default until a setter sets
/// it, so a test names each field its assertions read.
pub fn item(slug: &str, state: State) -> Item {
    Item {
        slug: slug.into(),
        state,
        ..Item::default()
    }
}

/// An item of `project` whose task reads "Do <slug>.", the shape most tests that join items to
/// projects or rows start from.
pub fn task(slug: &str, state: State, project: &str) -> Item {
    item(slug, state)
        .project(project)
        .text(format!("Do {slug}."))
}

/// One line as `agent-queue list --json` prints it, read through `parse`, so `title` is worded.
pub fn parsed(line: Value) -> Item {
    parse(&line.to_string()).remove(0)
}

fn own<'a>(v: impl Into<Option<&'a str>>) -> Option<String> {
    v.into().map(String::from)
}

impl Item {
    pub fn project(mut self, project: &str) -> Self {
        self.project = project.into();
        self
    }

    pub fn priority(mut self, priority: &str) -> Self {
        self.priority = priority.into();
        self
    }

    /// The task words (`task`).
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.item_text = text.into();
        self
    }

    /// The board row (`row`).
    pub fn row<'a>(mut self, row: impl Into<Option<&'a str>>) -> Self {
        self.row_id = own(row);
        self
    }

    /// Who queued it (`from`), named apart from `From::from`.
    pub fn origin<'a>(mut self, from: impl Into<Option<&'a str>>) -> Self {
        self.from = own(from);
        self
    }

    pub fn session<'a>(mut self, session: impl Into<Option<&'a str>>) -> Self {
        self.session = own(session);
        self
    }

    pub fn pr<'a>(mut self, pr: impl Into<Option<&'a str>>) -> Self {
        self.pr = own(pr);
        self
    }

    /// The ledger's queued stamp (`queued`).
    pub fn queued<'a>(mut self, at: impl Into<Option<&'a str>>) -> Self {
        self.filed = own(at);
        self
    }

    pub fn started<'a>(mut self, at: impl Into<Option<&'a str>>) -> Self {
        self.started = own(at);
        self
    }

    pub fn finished<'a>(mut self, at: impl Into<Option<&'a str>>) -> Self {
        self.finished = own(at);
        self
    }

    pub fn status<'a>(mut self, status: impl Into<Option<&'a str>>) -> Self {
        self.status = own(status);
        self
    }

    pub fn tags(mut self, tags: &str) -> Self {
        self.tags = tags.into();
        self
    }

    pub fn review<'a>(mut self, at: impl Into<Option<&'a str>>) -> Self {
        self.review = own(at);
        self
    }

    /// The landing result (`result`).
    pub fn result<'a>(mut self, result: impl Into<Option<&'a str>>) -> Self {
        self.result = own(result);
        self
    }

    /// The title line (`header_text`).
    pub fn header(mut self, title: &str) -> Self {
        self.header_text = title.into();
        self
    }

    pub fn model<'a>(mut self, model: impl Into<Option<&'a str>>) -> Self {
        self.model = own(model);
        self
    }

    /// The landing estimate (`lands`).
    pub fn lands<'a>(mut self, lands: impl Into<Option<&'a str>>) -> Self {
        self.lands = own(lands);
        self
    }

    /// The merge commit (`merged`), named apart from the `merged()` reader.
    pub fn merge(mut self, sha: &str) -> Self {
        self.merged = Some(sha.into());
        self
    }

    /// This item as agent-queue would print it, read back through `parse`.
    pub fn parsed(&self) -> Item {
        parsed(serde_json::to_value(self).unwrap())
    }

    /// Headers this builder has no setter for (`agent`, `trainee`), as agent-queue prints them.
    /// `headers` is a JSON object, `json!({"agent": "codex"})`.
    pub fn headers(mut self, headers: Value) -> Self {
        let Value::Object(map) = headers else {
            panic!("headers takes a JSON object")
        };
        self.extra.extend(map);
        self
    }
}
