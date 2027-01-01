//! Applying client ops: validation, then the store's primitives.

use super::events::ClientTimerExt;
use super::store::{native_kind, LKey, Tree};
use super::{EventMask, NodeId, Op, OpError};
use crate::protocol::{Mutation, PointerMask, Prop};
use crate::style::{Fills, Style};
use crate::view::ElementKind;

/// A client's `style` for its node of `kind`. A client says nothing of what the
/// kind does by default, which the Rust builder of the kind sets itself.
pub(crate) fn client_style(kind: ElementKind, mut style: Style) -> Style {
    if kind == ElementKind::Scroll {
        style.fills = Fills::Rest;
    }
    style
}

impl Tree {
    /// The key of a node the ops client owns: builder nodes are out of
    /// reach.
    pub(crate) fn owned(&self, id: NodeId) -> Result<LKey, OpError> {
        if id.0 >= NodeId::RESERVED {
            return Err(OpError::ReservedId(id));
        }
        self.key(id)
    }

    /// Apply one op from an ops client. Composites and themes need the
    /// runtime, which handles those ops itself
    /// (`composite::host::apply_op`); here they fail with
    /// [`OpError::NeedsRuntime`].
    pub(crate) fn apply_client_op(&mut self, op: Op) -> Result<(), OpError> {
        match op {
            Op::CreateNode {
                id,
                kind: super::NodeKind::Composite(_),
            } => return Err(OpError::NeedsRuntime(id)),
            Op::SetCompositeProp { id, .. } => return Err(OpError::NeedsRuntime(id)),
            Op::InsertSlotChild { parent, .. } => return Err(OpError::NeedsRuntime(parent)),
            Op::SetTheme { target, .. } => {
                let id = match target {
                    super::composite::ThemeTarget::Node(id) => id,
                    _ => NodeId(0),
                };
                return Err(OpError::NeedsRuntime(id));
            }
            // A cell grid is a composite of the runtime's (W6-D).
            Op::CreateNode {
                id,
                kind: super::NodeKind::CellGrid,
            } => return Err(OpError::NeedsRuntime(id)),
            // The app shell needs the runtime (alerts, menus, toolbars and
            // toasts live there): `runtime::shell_ops` carries these out.
            op @ (Op::AnswerDownload { .. }
            | Op::CancelDownload { .. }
            | Op::EndDownloads
            | Op::Batch { .. }
            | Op::SetRecord { .. }
            | Op::RemoveChildren { .. }
            | Op::Unreadable { .. }
            | Op::ShowAlert { .. }
            | Op::ShowFileDialog { .. }
            | Op::ShowDialog { .. }
            | Op::CloseDialog { .. }
            | Op::ShowToast { .. }
            | Op::SetCommands { .. }
            | Op::SetCommandState { .. }
            | Op::SetToolbar { .. }
            | Op::SetContextMenu { .. }) => return Err(OpError::Unsupported(op.name().into())),
            Op::SetWindowTitle { window, title } => {
                self.client_window(window)?;
                self.mutations
                    .push(Mutation::SetWindowTitle { window, title });
            }
            Op::SetWindowAppearance { window, appearance } => {
                self.client_window(window)?;
                self.mutations
                    .push(Mutation::SetWindowAppearance { window, appearance });
            }
            Op::FocusWindow { window } => {
                self.client_window(window)?;
                self.mutations.push(Mutation::FocusWindow { window });
            }
            Op::Announce {
                window,
                message,
                priority,
            } => {
                if let Some(window) = window {
                    self.client_window(window)?;
                }
                if !message.is_empty() {
                    self.mutations.push(Mutation::Announce {
                        window,
                        message,
                        priority,
                    });
                }
            }
            // No cell grid exists outside the runtime: every node is the
            // wrong kind.
            Op::UpdateCells { id, .. } => {
                self.owned(id)?;
                return Err(OpError::WrongKind {
                    id,
                    expected: super::NodeKind::CellGrid,
                });
            }
            // No table holds a live cell outside the runtime: the content is
            // disposed, as for a key that is no longer live.
            Op::AttachCell { content, .. } => {
                let key = self.attachable(content)?;
                self.remove(key);
            }
            Op::CreateNode { id, kind } => {
                if id.0 >= NodeId::RESERVED {
                    return Err(OpError::ReservedId(id));
                }
                if self.retired.contains(&id) {
                    return Err(OpError::DuplicateNode(id));
                }
                let kind = kind.element();
                let style = client_style(kind, Style::default());
                self.create(id, kind, &style, Vec::new(), false, 0)?;
            }
            Op::SetProp { id, prop } => {
                let key = self.owned(id)?;
                match prop {
                    Prop::Hidden(hidden) => self.set_hidden(key, hidden),
                    Prop::Focusable(focusable) => {
                        self.nodes[key].explicit_focusable = Some(focusable);
                        self.set_prop(key, prop);
                    }
                    Prop::PointerEvents(mask) => {
                        self.nodes[key].explicit_pointer = Some(mask);
                        self.set_prop(key, prop);
                    }
                    prop => self.set_prop(key, prop),
                }
            }
            Op::SetStyle { id, style } => {
                let key = self.owned(id)?;
                let kind = self.nodes[key].kind;
                self.set_style(key, kind, &client_style(kind, style));
            }
            Op::InsertChild {
                parent,
                child,
                before,
            } => self.insert_child(parent, child, before)?,
            Op::RemoveNode { id } => {
                let key = self.owned(id)?;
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
                let key = self.owned(root)?;
                let node = &self.nodes[key];
                if node.parent.is_some()
                    || node.window.is_some()
                    || node.is_root
                    || node.slot_owner.is_some()
                {
                    return Err(OpError::RootNotDetached(root));
                }
                self.open_window(window, &options, key, true);
            }
            Op::CloseWindow { window } => {
                match self.window(window) {
                    None => return Err(OpError::UnknownWindow(window)),
                    Some(w) if !w.client => return Err(OpError::WindowNotOwned(window)),
                    Some(_) => {}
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
            Op::RegisterFont {
                family,
                source,
                figures,
            } => {
                let mut registration = crate::fonts::FontRegistration::new(family.clone(), source);
                registration.figures = figures;
                crate::fonts::register(registration).map_err(|e| OpError::Font {
                    family,
                    reason: e.to_string(),
                })?;
                // The re-measure and re-send follow at the next layout
                // (`Tree::refresh_fonts`).
                self.layout_dirty = true;
            }
            Op::StopTimer { id } => {
                if let Some(proto) = self.client_timer(id) {
                    self.client_timers.remove(&proto);
                    self.mutations.push(Mutation::StopTimer { id: proto });
                }
            }
            Op::SetText { id, text, seq } => {
                let key = self.owned(id)?;
                // The user edited the text after the edit the client last
                // saw: the client is answering stale text.
                if seq >= self.nodes[key].text_seq {
                    self.set_prop(key, Prop::Text(text));
                }
            }
            Op::Focus { id } => {
                let key = self.owned(id)?;
                if let Some(widget) = self.nodes[key].widget {
                    self.ask_focus(super::store::FocusTarget::Widget(widget));
                }
            }
        }
        Ok(())
    }

    /// A window the ops client opened and that is still open.
    pub(crate) fn client_window(&self, window: crate::protocol::WindowId) -> Result<(), OpError> {
        match self.window(window) {
            None => Err(OpError::UnknownWindow(window)),
            Some(w) if !w.client => Err(OpError::WindowNotOwned(window)),
            Some(_) => Ok(()),
        }
    }

    /// The key of `content`, a detached node the ops client owns, for
    /// `Op::AttachCell` and `Op::ShowDialog`.
    pub(crate) fn attachable(&self, content: NodeId) -> Result<LKey, OpError> {
        let key = self.owned(content)?;
        let node = &self.nodes[key];
        if node.parent.is_some()
            || node.window.is_some()
            || node.is_root
            || node.slot_owner.is_some()
        {
            return Err(OpError::RootNotDetached(content));
        }
        Ok(key)
    }

    fn insert_child(
        &mut self,
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), OpError> {
        let parent_key = self.owned(parent)?;
        let child_key = self.owned(child)?;
        let cannot = OpError::CannotInsert { parent, child };
        if self.nodes[child_key].is_root
            || child_key == parent_key
            || self.nodes[child_key].slot_owner.is_some()
        {
            return Err(cannot);
        }
        let position = |tree: &Tree, of: NodeId| -> Result<usize, OpError> {
            let key = tree.owned(of)?;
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
                    None => self.content_len(parent_key),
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
                // `child` must not be `parent` or one of its ancestors
                // (slot owners included).
                if self.is_within(parent_key, child_key) {
                    return Err(cannot);
                }
                let at = match before {
                    Some(b) => Some(position(self, b)?),
                    None => Some(self.content_len(parent_key)),
                };
                self.insert(parent_key, child_key, at);
                Ok(())
            }
        }
    }

    /// Whether `key` is `ancestor` or below it, following parents and the
    /// composites whose slots hold nodes.
    pub(crate) fn is_within(&self, key: LKey, ancestor: LKey) -> bool {
        let mut cursor = Some(key);
        while let Some(k) = cursor {
            if k == ancestor {
                return true;
            }
            let node = &self.nodes[k];
            cursor = node
                .parent
                .or_else(|| node.slot_owner.and_then(|o| self.ids.get(&o).copied()));
        }
        false
    }

    fn listen(&mut self, id: NodeId, events: EventMask) -> Result<(), OpError> {
        let key = self.owned(id)?;
        self.nodes[key].listen = events;
        if self.nodes[key].kind == ElementKind::Surface
            && native_kind(ElementKind::Surface).is_some()
        {
            // As the builders do for `on_click`, `on_hover` and
            // `on_key_down`: a surface that reports these must be
            // interactive natively, and the keyboard must reach it.
            self.set_prop(key, Prop::Clickable(events.contains(EventMask::CLICKED)));
            self.set_prop(key, Prop::Hoverable(events.contains(EventMask::HOVER)));
            // Focusable as the client set it, else as the listeners need;
            // dropping the listeners drops a tab stop they added.
            let wants_keys =
                events.contains(EventMask::CLICKED) || events.contains(EventMask::KEY_DOWN);
            let focusable = self.nodes[key].explicit_focusable.unwrap_or(wants_keys);
            let shown = self.nodes[key]
                .applied_props
                .contains(&Prop::Focusable(true));
            if focusable != shown {
                self.set_prop(key, Prop::Focusable(focusable));
            }
            // As `on_pointer`: presses and drags, unless the client set
            // the mask itself.
            let listened = match events.contains(EventMask::POINTER) {
                true => PointerMask::PRESS | PointerMask::DRAG,
                false => PointerMask::NONE,
            };
            let mask = self.nodes[key].explicit_pointer.unwrap_or(listened);
            let shown = self.nodes[key].applied_props.iter().find_map(|p| match p {
                Prop::PointerEvents(mask) => Some(*mask),
                _ => None,
            });
            if mask != shown.unwrap_or(PointerMask::NONE) {
                self.set_prop(key, Prop::PointerEvents(mask));
            }
        }
        Ok(())
    }
}
