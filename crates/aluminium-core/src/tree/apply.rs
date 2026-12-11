//! Applying client ops: validation, then the store's primitives.

use super::events::ClientTimerExt;
use super::store::{native_kind, Tree};
use super::{EventMask, NodeId, Op, OpError};
use crate::protocol::{Mutation, Prop};
use crate::style::Style;
use crate::view::ElementKind;

impl Tree {
    /// Apply one op from an ops client.
    pub(crate) fn apply_client_op(&mut self, op: Op) -> Result<(), OpError> {
        match op {
            Op::CreateNode { id, kind } => {
                if id.0 >= NodeId::RESERVED {
                    return Err(OpError::ReservedId(id));
                }
                if self.retired.contains(&id) {
                    return Err(OpError::DuplicateNode(id));
                }
                self.create(id, kind.element(), &Style::default(), Vec::new(), false, 0)?;
            }
            Op::SetProp { id, prop } => {
                let key = self.key(id)?;
                match prop {
                    Prop::Hidden(hidden) => self.set_hidden(key, hidden),
                    prop => self.set_prop(key, prop),
                }
            }
            Op::SetStyle { id, style } => {
                let key = self.key(id)?;
                let kind = self.nodes[key].kind;
                self.set_style(key, kind, &style);
            }
            Op::InsertChild {
                parent,
                child,
                before,
            } => self.insert_child(parent, child, before)?,
            Op::RemoveNode { id } => {
                let key = self.key(id)?;
                if self.nodes[key].is_root {
                    return Err(OpError::IsWindowRoot(id));
                }
                self.remove(key);
            }
            Op::Listen { id, events } => self.listen(id, events)?,
            Op::OpenWindow {
                window,
                options,
                root,
            } => {
                if self.used_windows.contains(&window) {
                    return Err(OpError::DuplicateWindow(window));
                }
                let key = self.key(root)?;
                let node = &self.nodes[key];
                if node.parent.is_some() || node.window.is_some() || node.is_root {
                    return Err(OpError::RootNotDetached(root));
                }
                self.open_window(window, &options, key, true);
            }
            Op::CloseWindow { window } => {
                if self.window(window).is_none() {
                    return Err(OpError::UnknownWindow(window));
                }
                self.close_window(window);
            }
            Op::StartTimer { id, ms, repeat } => {
                if ms == 0 {
                    return Err(OpError::ZeroDuration);
                }
                if self.client_timer(id).is_some() {
                    return Err(OpError::DuplicateTimer(id));
                }
                let proto = self.alloc_timer();
                self.client_timers.insert(
                    proto,
                    super::store::ClientTimer {
                        client_id: id,
                        repeat,
                    },
                );
                self.mutations.push(Mutation::StartTimer { id: proto, ms });
            }
            Op::StopTimer { id } => {
                if let Some(proto) = self.client_timer(id) {
                    self.client_timers.remove(&proto);
                    self.mutations.push(Mutation::StopTimer { id: proto });
                }
            }
            Op::SetText { id, text, seq } => {
                let key = self.key(id)?;
                // The user edited the text after the edit the client last
                // saw: the client is answering stale text.
                if seq >= self.nodes[key].text_seq {
                    self.set_prop(key, Prop::Text(text));
                }
            }
            Op::Focus { id } => {
                let key = self.key(id)?;
                if let Some(widget) = self.nodes[key].widget {
                    if !self.pending_focus.contains(&widget) {
                        self.pending_focus.push(widget);
                    }
                }
            }
        }
        Ok(())
    }

    fn insert_child(
        &mut self,
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), OpError> {
        let parent_key = self.key(parent)?;
        let child_key = self.key(child)?;
        let cannot = OpError::CannotInsert { parent, child };
        if self.nodes[child_key].is_root || child_key == parent_key {
            return Err(cannot);
        }
        let position = |tree: &Tree, of: NodeId| -> Result<usize, OpError> {
            let key = tree.key(of)?;
            tree.nodes[parent_key]
                .children
                .iter()
                .position(|c| *c == key)
                .ok_or(OpError::NotAChild { parent, child: of })
        };
        match self.nodes[child_key].parent {
            // A move among the same parent's children.
            Some(p) if p == parent_key => {
                let from = position(self, child)?;
                let mut to = match before {
                    Some(b) if b == child => return Ok(()),
                    Some(b) => position(self, b)?,
                    None => self.nodes[parent_key].children.len(),
                };
                if to > from {
                    to -= 1;
                }
                if to != from {
                    self.move_child(parent_key, from, to);
                }
                Ok(())
            }
            Some(_) => Err(cannot),
            None => {
                // `child` must not be `parent` or one of its ancestors.
                let mut cursor = self.nodes[parent_key].parent;
                while let Some(k) = cursor {
                    if k == child_key {
                        return Err(cannot);
                    }
                    cursor = self.nodes[k].parent;
                }
                let at = before.map(|b| position(self, b)).transpose()?;
                self.insert(parent_key, child_key, at);
                Ok(())
            }
        }
    }

    fn listen(&mut self, id: NodeId, events: EventMask) -> Result<(), OpError> {
        let key = self.key(id)?;
        self.nodes[key].listen = events;
        if self.nodes[key].kind == ElementKind::Surface
            && native_kind(ElementKind::Surface).is_some()
        {
            // As the builders do for `on_click`, `on_hover` and
            // `on_key_down`: a surface that reports these must be
            // interactive natively, and the keyboard must reach it.
            self.set_prop(key, Prop::Clickable(events.contains(EventMask::CLICKED)));
            self.set_prop(key, Prop::Hoverable(events.contains(EventMask::HOVER)));
            let wants_keys =
                events.contains(EventMask::CLICKED) || events.contains(EventMask::KEY_DOWN);
            let explicit = self.nodes[key]
                .applied_props
                .iter()
                .any(|p| matches!(p, Prop::Focusable(_)));
            if wants_keys && !explicit {
                self.set_prop(key, Prop::Focusable(true));
            }
        }
        Ok(())
    }
}
