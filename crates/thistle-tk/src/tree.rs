// SPDX-License-Identifier: BSD-3-Clause
//! Arena-based widget tree.
//!
//! Widgets are stored in a flat [`Vec`](alloc::vec::Vec) arena indexed by
//! [`WidgetId`].  Each node tracks its parent and up to 32 children (using
//! [`heapless::Vec`]).
//!
//! The tree owns all widgets. Apps manipulate widgets through their
//! [`WidgetId`] handles via methods on [`UiTree`].

use alloc::vec::Vec;
use embedded_graphics::{prelude::Point, primitives::Rectangle};
use heapless::Vec as HVec;

use crate::widget::{DropdownWidget, Widget, WidgetId};

/// Maximum number of children per node.
pub const MAX_CHILDREN: usize = 32;

// ---------------------------------------------------------------------------
// Internal node
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Node {
    widget: Widget,
    parent: Option<WidgetId>,
    children: HVec<WidgetId, MAX_CHILDREN>,
    /// Generation counter — incremented on removal to invalidate stale ids.
    generation: u16,
    /// `true` when this slot is occupied.
    alive: bool,
}

// ---------------------------------------------------------------------------
// Dirty-rect helpers
// ---------------------------------------------------------------------------

/// Compute the smallest rectangle that contains both `a` and `b`.
fn union_rect(a: Rectangle, b: Rectangle) -> Rectangle {
    let a_x2 = a.top_left.x + a.size.width as i32;
    let a_y2 = a.top_left.y + a.size.height as i32;
    let b_x2 = b.top_left.x + b.size.width as i32;
    let b_y2 = b.top_left.y + b.size.height as i32;

    let min_x = a.top_left.x.min(b.top_left.x);
    let min_y = a.top_left.y.min(b.top_left.y);
    let max_x = a_x2.max(b_x2);
    let max_y = a_y2.max(b_y2);

    Rectangle::new(
        Point::new(min_x, min_y),
        embedded_graphics::geometry::Size::new((max_x - min_x) as u32, (max_y - min_y) as u32),
    )
}

// ---------------------------------------------------------------------------
// UiTree
// ---------------------------------------------------------------------------

/// An arena-backed tree of widgets.
///
/// The root node is created at construction time and always lives at index 0.
pub struct UiTree {
    nodes: Vec<Node>,
    root: WidgetId,
    /// Free-list of removed node indices for reuse.
    free: Vec<WidgetId>,
    /// The widget that currently holds keyboard / input focus.
    focus: Option<WidgetId>,
    /// Accumulated dirty region — the union of all widgets marked dirty since
    /// the last call to [`clear_dirty_rect`](UiTree::clear_dirty_rect).
    dirty_rect: Option<Rectangle>,
}

impl UiTree {
    /// Create a new tree with the given widget as root.
    pub fn new(root_widget: Widget) -> Self {
        let root_node = Node {
            widget: root_widget,
            parent: None,
            children: HVec::new(),
            generation: 0,
            alive: true,
        };
        Self {
            nodes: alloc::vec![root_node],
            root: 0,
            free: Vec::new(),
            focus: None,
            dirty_rect: None,
        }
    }

    /// The id of the root widget (always `0`).
    pub fn root(&self) -> WidgetId {
        self.root
    }

    // -- Focus management --------------------------------------------------

    /// Get the currently focused widget id, if any.
    pub fn focus(&self) -> Option<WidgetId> {
        self.focus
    }

    /// Set input focus to the given widget (or `None` to clear).
    ///
    /// Also updates the `focused` flag on the old and new widgets so the
    /// renderer can draw a focus ring.
    pub fn set_focus(&mut self, id: Option<WidgetId>) {
        // Clear focused on the previous widget.
        if let Some(old) = self.focus {
            if let Some(node) = self.nodes.get_mut(old as usize).filter(|n| n.alive) {
                node.widget.common_mut().focused = false;
                node.widget.common_mut().dirty = true;
            }
        }
        // Set focused on the new widget.
        if let Some(new) = id {
            if let Some(node) = self.nodes.get_mut(new as usize).filter(|n| n.alive) {
                node.widget.common_mut().focused = true;
                node.widget.common_mut().dirty = true;
            }
        }
        self.focus = id;
    }

    // -- Accessors ---------------------------------------------------------

    /// Get a shared reference to a widget by id.
    ///
    /// Returns `None` if the id is invalid or the node has been removed.
    pub fn get(&self, id: WidgetId) -> Option<&Widget> {
        self.nodes
            .get(id as usize)
            .filter(|n| n.alive)
            .map(|n| &n.widget)
    }

    /// Get a mutable reference to a widget by id.
    pub fn get_mut(&mut self, id: WidgetId) -> Option<&mut Widget> {
        self.nodes
            .get_mut(id as usize)
            .filter(|n| n.alive)
            .map(|n| &mut n.widget)
    }

    /// Return the children ids of a node.  Returns an empty slice for leaf
    /// nodes or invalid ids.
    pub fn children(&self, id: WidgetId) -> &[WidgetId] {
        self.nodes
            .get(id as usize)
            .filter(|n| n.alive)
            .map(|n| n.children.as_slice())
            .unwrap_or(&[])
    }

    /// Return the parent id of a node.
    pub fn parent(&self, id: WidgetId) -> Option<WidgetId> {
        self.nodes
            .get(id as usize)
            .filter(|n| n.alive)
            .and_then(|n| n.parent)
    }

    // -- Mutation -----------------------------------------------------------

    /// Add a child widget under `parent`.
    ///
    /// Returns the new widget's id, or `None` if the parent is invalid or its
    /// children list is full.
    pub fn add_child(&mut self, parent: WidgetId, mut widget: Widget) -> Option<WidgetId> {
        // Validate parent.
        if !self.nodes.get(parent as usize).is_some_and(|n| n.alive) {
            return None;
        }

        // Allocate a node (reuse free slot or push new).
        let id = if let Some(free_id) = self.free.pop() {
            let slot = &mut self.nodes[free_id as usize];
            slot.widget = {
                widget.common_mut().id = free_id;
                widget
            };
            slot.parent = Some(parent);
            slot.children.clear();
            slot.generation = slot.generation.wrapping_add(1);
            slot.alive = true;
            free_id
        } else {
            let id = self.nodes.len() as WidgetId;
            widget.common_mut().id = id;
            self.nodes.push(Node {
                widget,
                parent: Some(parent),
                children: HVec::new(),
                generation: 0,
                alive: true,
            });
            id
        };

        // Add to parent's children list.
        let parent_node = &mut self.nodes[parent as usize];
        if parent_node.children.push(id).is_err() {
            // Children list full — rollback.
            self.nodes[id as usize].alive = false;
            self.free.push(id);
            return None;
        }

        Some(id)
    }

    /// Remove a widget and all its descendants from the tree.
    ///
    /// Returns `true` if the widget was found and removed.
    pub fn remove(&mut self, id: WidgetId) -> bool {
        if id == self.root {
            return false; // cannot remove root
        }
        if !self.nodes.get(id as usize).is_some_and(|n| n.alive) {
            return false;
        }

        // Collect descendants depth-first.
        let mut to_remove = alloc::vec::Vec::new();
        self.collect_subtree(id, &mut to_remove);

        // Unlink from parent.
        if let Some(parent_id) = self.nodes[id as usize].parent {
            let parent = &mut self.nodes[parent_id as usize];
            if let Some(pos) = parent.children.iter().position(|&c| c == id) {
                parent.children.swap_remove(pos);
            }
        }

        // Mark all as dead.
        for &rid in &to_remove {
            self.nodes[rid as usize].alive = false;
            self.nodes[rid as usize].children.clear();
            self.free.push(rid);

            // Clear focus if removed.
            if self.focus == Some(rid) {
                self.focus = None;
            }
        }

        true
    }

    /// Mark a widget (and its ancestors) as dirty so the renderer knows to
    /// repaint.  Also expands the accumulated dirty rectangle to include the
    /// widget's bounds.
    pub fn mark_dirty(&mut self, id: WidgetId) {
        // Expand the dirty rect to include this widget's bounds.
        if let Some(node) = self.nodes.get(id as usize).filter(|n| n.alive) {
            let c = node.widget.common();
            let mut widget_rect = Rectangle::new(
                Point::new(c.pos.x, c.pos.y),
                embedded_graphics::geometry::Size::new(c.size.w, c.size.h),
            );
            if let Widget::Dropdown(dropdown) = &node.widget {
                let scroll_y = self.scroll_offset_at(id);
                widget_rect.top_left.y -= scroll_y;
                if dropdown.open {
                    widget_rect = union_rect(widget_rect, dropdown_popup_rect(dropdown, scroll_y));
                }
            }
            self.dirty_rect = Some(match self.dirty_rect {
                Some(existing) => union_rect(existing, widget_rect),
                None => widget_rect,
            });
        }

        let mut current = Some(id);
        while let Some(cid) = current {
            if let Some(node) = self.nodes.get_mut(cid as usize).filter(|n| n.alive) {
                node.widget.common_mut().dirty = true;
                current = node.parent;
            } else {
                break;
            }
        }
    }

    /// Return the accumulated dirty rectangle, or `None` if nothing is dirty.
    pub fn get_dirty_rect(&self) -> Option<Rectangle> {
        self.dirty_rect
    }

    /// Clear the accumulated dirty rectangle.
    pub fn clear_dirty_rect(&mut self) {
        self.dirty_rect = None;
    }

    /// Clear the dirty flag on every widget in the tree.
    pub fn clear_dirty(&mut self) {
        for node in self.nodes.iter_mut().filter(|n| n.alive) {
            node.widget.common_mut().dirty = false;
        }
    }

    // -- Traversal ----------------------------------------------------------

    /// Walk the tree depth-first (pre-order) starting from `start`, calling
    /// `visitor` for each alive node.  If `visitor` returns `false`, the
    /// subtree rooted at that node is skipped.
    pub fn walk<F>(&self, start: WidgetId, visitor: &mut F)
    where
        F: FnMut(WidgetId, &Widget) -> bool,
    {
        if let Some(node) = self.nodes.get(start as usize).filter(|n| n.alive) {
            if !node.widget.common().visible {
                return;
            }
            if visitor(start, &node.widget) {
                // Visit children.  We need to clone the children list because
                // the borrow checker won't let us hold &self while iterating.
                let children: HVec<WidgetId, MAX_CHILDREN> = node.children.clone();
                for &child in children.iter() {
                    self.walk(child, visitor);
                }
            }
        }
    }

    /// Find an open dropdown option at `(x, y)`, or the deepest widget at that point.
    ///
    /// Returns `None` if no visible widget contains the point.
    pub fn find_at_point(&self, x: i32, y: i32) -> Option<WidgetId> {
        let point = Point::new(x, y);
        // Popups paint in tree order, so the last matching popup is on top.
        let mut popup = None;
        self.walk_open_dropdowns(&mut |id, dropdown, scroll_y| {
            if dropdown_popup_rect(dropdown, scroll_y).contains(point) {
                popup = Some(id);
            }
        });
        popup.or_else(|| self.find_at_point_rec(self.root, point, 0))
    }

    // -- Internal helpers ---------------------------------------------------

    pub(crate) fn scroll_offset_at(&self, mut id: WidgetId) -> i32 {
        let mut scroll_y = 0;
        while let Some(parent) = self.parent(id) {
            if let Some(Widget::Container(container)) = self.get(parent) {
                scroll_y += container.scroll_offset;
            }
            id = parent;
        }
        scroll_y
    }

    pub(crate) fn rendered_children(
        &self,
        id: WidgetId,
        scroll_y: i32,
    ) -> impl DoubleEndedIterator<Item = (WidgetId, i32)> + '_ {
        let scroll = match self.get(id) {
            Some(Widget::Container(container)) if container.scroll_offset != 0 => Some(container),
            _ => None,
        };
        let child_scroll = scroll_y + scroll.map_or(0, |container| container.scroll_offset);
        self.children(id).iter().copied().filter_map(move |child| {
            if let Some(container) = scroll {
                let c = self.get(child)?.common();
                let top = c.pos.y - child_scroll;
                let clip_top = container.common.pos.y - scroll_y;
                let clip_bottom = clip_top + container.common.size.h as i32;
                if top + c.size.h as i32 <= clip_top || top >= clip_bottom {
                    return None;
                }
            }
            Some((child, child_scroll))
        })
    }

    pub(crate) fn walk_open_dropdowns(
        &self,
        visitor: &mut impl FnMut(WidgetId, &DropdownWidget, i32),
    ) {
        self.walk_open_dropdowns_rec(self.root, 0, visitor);
    }

    fn walk_open_dropdowns_rec(
        &self,
        id: WidgetId,
        scroll_y: i32,
        visitor: &mut impl FnMut(WidgetId, &DropdownWidget, i32),
    ) {
        let Some(widget) = self.get(id).filter(|widget| widget.common().visible) else {
            return;
        };
        if let Widget::Dropdown(dropdown) = widget {
            if dropdown.open {
                visitor(id, dropdown, scroll_y);
            }
        }
        for (child, child_scroll) in self.rendered_children(id, scroll_y) {
            self.walk_open_dropdowns_rec(child, child_scroll, visitor);
        }
    }

    fn find_at_point_rec(&self, id: WidgetId, point: Point, scroll_y: i32) -> Option<WidgetId> {
        let c = self.get(id)?.common();
        if !c.visible {
            return None;
        }

        // Check children in reverse order (last child is drawn on top).
        for (child, child_scroll) in self.rendered_children(id, scroll_y).rev() {
            if let Some(hit) = self.find_at_point_rec(child, point, child_scroll) {
                return Some(hit);
            }
        }

        let bounds = Rectangle::new(
            Point::new(c.pos.x, c.pos.y - scroll_y),
            embedded_graphics::geometry::Size::new(c.size.w, c.size.h),
        );
        bounds.contains(point).then_some(id)
    }

    fn collect_subtree(&self, id: WidgetId, out: &mut alloc::vec::Vec<WidgetId>) {
        out.push(id);
        if let Some(node) = self.nodes.get(id as usize).filter(|n| n.alive) {
            for &child in node.children.iter() {
                self.collect_subtree(child, out);
            }
        }
    }
}

pub(crate) fn dropdown_popup_rect(dropdown: &DropdownWidget, scroll_y: i32) -> Rectangle {
    let c = &dropdown.common;
    Rectangle::new(
        Point::new(c.pos.x, c.pos.y - scroll_y + c.size.h as i32),
        embedded_graphics::geometry::Size::new(c.size.w, c.size.h * dropdown.options.len() as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::*;

    fn label(text: &str) -> Widget {
        let mut l = LabelWidget::default();
        let _ = l.text.push_str(text);
        Widget::Label(l)
    }

    #[test]
    fn add_and_get() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        let child = tree.add_child(tree.root(), label("hello")).unwrap();

        assert!(tree.get(child).is_some());
        assert_eq!(tree.children(tree.root()).len(), 1);
    }

    #[test]
    fn remove_subtree() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        let a = tree
            .add_child(tree.root(), Widget::Container(ContainerWidget::default()))
            .unwrap();
        let _b = tree.add_child(a, label("nested")).unwrap();

        assert!(tree.remove(a));
        assert!(tree.get(a).is_none());
        assert!(tree.children(tree.root()).is_empty());
    }

    #[test]
    fn cannot_remove_root() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        assert!(!tree.remove(tree.root()));
    }

    #[test]
    fn walk_visits_all() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        tree.add_child(tree.root(), label("a")).unwrap();
        tree.add_child(tree.root(), label("b")).unwrap();

        let mut visited = alloc::vec::Vec::new();
        tree.walk(tree.root(), &mut |id, _| {
            visited.push(id);
            true
        });
        assert_eq!(visited.len(), 3); // root + 2 children
    }

    #[test]
    fn find_at_point_basic() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        {
            let root = tree.get_mut(tree.root()).unwrap();
            let c = root.common_mut();
            c.pos = Pos { x: 0, y: 0 };
            c.size = Size { w: 100, h: 100 };
        }

        let child = tree.add_child(tree.root(), label("btn")).unwrap();
        {
            let w = tree.get_mut(child).unwrap();
            let c = w.common_mut();
            c.pos = Pos { x: 10, y: 10 };
            c.size = Size { w: 50, h: 20 };
        }

        assert_eq!(tree.find_at_point(15, 15), Some(child));
        assert_eq!(tree.find_at_point(80, 80), Some(tree.root()));
        assert_eq!(tree.find_at_point(200, 200), None);
    }

    #[test]
    fn find_at_point_hits_partially_visible_child_past_scrolled_parent() {
        let mut root = ContainerWidget::default();
        root.common.size = Size { w: 100, h: 100 };
        root.scroll_offset = 10;
        let mut tree = UiTree::new(Widget::Container(root));

        let mut inner = ContainerWidget::default();
        inner.common.pos = Pos { x: 0, y: 20 };
        inner.common.size = Size { w: 100, h: 60 };
        inner.scroll_offset = 15;
        let inner = tree
            .add_child(tree.root(), Widget::Container(inner))
            .unwrap();

        let mut child = label("partially visible");
        child.common_mut().pos = Pos { x: 0, y: 70 };
        child.common_mut().size = Size { w: 100, h: 30 };
        let child = tree.add_child(inner, child).unwrap();

        let mut culled = label("fully culled");
        culled.common_mut().pos = Pos { x: 0, y: 95 };
        culled.common_mut().size = Size { w: 100, h: 30 };
        tree.add_child(inner, culled).unwrap();

        // The culled child starts at screen y=70 and would otherwise win.
        assert_eq!(tree.find_at_point(5, 80), Some(tree.root()));
        assert_eq!(tree.find_at_point(5, 72), Some(child));
    }

    #[test]
    fn dirty_propagates_to_ancestors() {
        let mut tree = UiTree::new(Widget::Container(ContainerWidget::default()));
        let child = tree.add_child(tree.root(), label("x")).unwrap();
        tree.clear_dirty();

        tree.mark_dirty(child);
        assert!(tree.get(child).unwrap().common().dirty);
        assert!(tree.get(tree.root()).unwrap().common().dirty);
    }
}
