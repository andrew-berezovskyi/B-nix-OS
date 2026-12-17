//! Checked declarative geometry and leaf damage for one toolkit view.

use crate::{ModalId, Target, WidgetId};

pub const MAX_DEPTH: usize = 16;
pub const MAX_NODES: usize = 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub size: Size,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusProps {
    pub modal: Option<ModalId>,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Leaf {
    pub id: WidgetId,
    pub size: Size,
    pub focus: Option<FocusProps>,
    /// Change whenever content or appearance affecting this leaf changes.
    pub paint_revision: u64,
}

pub enum Node<'a> {
    Leaf(Leaf),
    Group {
        axis: Axis,
        gap: u32,
        children: &'a [Node<'a>],
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub leaf: Leaf,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Depth,
    NodeLimit,
    LeafCapacity,
    DuplicateWidget,
    EmptyLeaf,
    Geometry,
    OutsideViewport,
}

pub struct Layout<const CAPACITY: usize> {
    placements: [Option<Placement>; CAPACITY],
    count: usize,
    size: Size,
}

impl<const CAPACITY: usize> Layout<CAPACITY> {
    /// Place a tree at the viewport origin. Groups align children to their
    /// leading edge and insert their gap between consecutive children.
    pub fn compile(root: &Node<'_>, viewport: Size) -> Result<Self, Error> {
        let mut layout = Self {
            placements: [None; CAPACITY],
            count: 0,
            size: Size::default(),
        };
        let mut remaining = MAX_NODES;
        layout.size = layout.place(root, (0, 0), 0, &mut remaining)?;
        if layout.size.width > viewport.width || layout.size.height > viewport.height {
            return Err(Error::OutsideViewport);
        }
        Ok(layout)
    }

    pub const fn size(&self) -> Size {
        self.size
    }

    pub fn placements(&self) -> impl ExactSizeIterator<Item = Placement> + '_ {
        self.placements[..self.count]
            .iter()
            .map(|item| item.expect("populated layout placement"))
    }

    /// Tree order is paint order and keyboard traversal order. A caller can
    /// supply these declarations to the focus owner for this view.
    pub fn focus_targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.placements().filter_map(|placement| {
            let focus = placement.leaf.focus?;
            Some(Target {
                id: placement.leaf.id,
                modal: focus.modal,
                visible: true,
                enabled: focus.enabled,
            })
        })
    }

    /// Report old and new regions for geometry changes, the old rectangle
    /// for removal, and the current rectangle for addition or paint changes.
    /// The destination clips regions if the viewport size changed.
    pub fn dirty_since(&self, before: &Self, mut report: impl FnMut(Rect)) {
        for old in before.placements() {
            match self.find(old.leaf.id) {
                None => report(old.rect),
                Some(new) if old.rect != new.rect => {
                    report(old.rect);
                    report(new.rect);
                }
                Some(new) if old.leaf != new.leaf => report(new.rect),
                Some(_) => {}
            }
        }
        for new in self.placements() {
            if before.find(new.leaf.id).is_none() {
                report(new.rect);
            }
        }
    }

    fn find(&self, id: WidgetId) -> Option<Placement> {
        self.placements().find(|placement| placement.leaf.id == id)
    }

    fn place(
        &mut self,
        node: &Node<'_>,
        origin: (u32, u32),
        depth: usize,
        remaining: &mut usize,
    ) -> Result<Size, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::Depth);
        }
        *remaining = remaining.checked_sub(1).ok_or(Error::NodeLimit)?;
        match node {
            Node::Leaf(leaf) => {
                if leaf.size.width == 0 || leaf.size.height == 0 {
                    return Err(Error::EmptyLeaf);
                }
                if self.count == CAPACITY {
                    return Err(Error::LeafCapacity);
                }
                if self.find(leaf.id).is_some() {
                    return Err(Error::DuplicateWidget);
                }
                add(origin.0, leaf.size.width)?;
                add(origin.1, leaf.size.height)?;
                self.placements[self.count] = Some(Placement {
                    leaf: *leaf,
                    rect: Rect {
                        x: origin.0,
                        y: origin.1,
                        size: leaf.size,
                    },
                });
                self.count += 1;
                Ok(leaf.size)
            }
            Node::Group {
                axis,
                gap,
                children,
            } => {
                let mut size = Size::default();
                for (index, child) in children.iter().enumerate() {
                    let spacing = if index == 0 { 0 } else { *gap };
                    match axis {
                        Axis::Row => {
                            let x = add(size.width, spacing)?;
                            let placed = self.place(
                                child,
                                (add(origin.0, x)?, origin.1),
                                depth + 1,
                                remaining,
                            )?;
                            size.width = add(x, placed.width)?;
                            size.height = size.height.max(placed.height);
                        }
                        Axis::Column => {
                            let y = add(size.height, spacing)?;
                            let placed = self.place(
                                child,
                                (origin.0, add(origin.1, y)?),
                                depth + 1,
                                remaining,
                            )?;
                            size.width = size.width.max(placed.width);
                            size.height = add(y, placed.height)?;
                        }
                    }
                }
                Ok(size)
            }
        }
    }
}

fn add(a: u32, b: u32) -> Result<u32, Error> {
    a.checked_add(b).ok_or(Error::Geometry)
}

#[cfg(test)]
mod tests;
