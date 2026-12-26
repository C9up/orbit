//! What the system's screen reader is told, through accesskit: the mounted
//! views as a tree of roles, names and states. Built only while one listens.
//!
//! `Says` is what src/semantics.ts sends with a node. A view that says nothing
//! is not in the tree: what it holds is its parent's.

use std::collections::HashMap;

use accesskit::{
    Action, Affine, Live, Node, NodeId, Rect, Role, TextPosition, TextSelection, Toggled, TreeId,
    TreeInfo, TreeUpdate,
};
use serde_json::Value;
use vello::kurbo;

use crate::menu::{Act, Menu};
use crate::menubar::{self, Bar};
use crate::scene::{Kind, Scene, View};

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Says {
    role: String,
    level: usize,
    /// It can be pressed.
    pub press: bool,
    /// It hears the keys typed in it.
    pub keys: bool,
    pub disabled: bool,
    pub hidden: bool,
    /// `pointer-events: none`: the mouse goes through it, and through what it
    /// holds but for what says false.
    pub through: Option<bool>,
    /// `user-select`: whether the mouse selects the texts it holds.
    pub select: Option<bool>,
    /// Held by it, the window moves.
    pub drag: bool,
    /// The right button opens a menu of the app's.
    pub menu: bool,
    /// Floats above the app (`overlay()`).
    pub layer: bool,
    /// The root of another window than the app's.
    pub window: Option<i32>,
    pub modal: bool,
    pub tabindex: Option<i64>,
    /// A toolbar whose arrows are up and down.
    pub vertical: bool,
    label: String,
    pub id: String,
    labelled_by: String,
    described_by: String,
    names: String,
    /// The one of its choices it is on, by its id.
    active: String,
    checked: Option<Toggled>,
    expanded: Option<bool>,
    selected: Option<bool>,
    value: Option<[f64; 3]>,
    live: Option<Live>,
}

impl Says {
    /// Its controls are one stop for Tab, and the arrows go among them.
    pub fn toolbar(&self) -> bool {
        self.role == "toolbar"
    }

    /// Something to act on, whose words are not to be selected.
    pub fn control(&self) -> bool {
        matches!(
            self.role.as_str(),
            "button"
                | "checkbox"
                | "combobox"
                | "listbox"
                | "menu"
                | "menubar"
                | "menuitem"
                | "menuitemcheckbox"
                | "menuitemradio"
                | "option"
                | "radio"
                | "separator"
                | "slider"
                | "switch"
                | "tab"
                | "toolbar"
                | "treeitem"
        )
    }

    /// A table's.
    pub fn cell(&self) -> bool {
        matches!(
            self.role.as_str(),
            "cell" | "gridcell" | "columnheader" | "rowheader"
        )
    }

    pub fn read(said: &Value) -> Says {
        let text = |key: &str| said[key].as_str().unwrap_or("").to_owned();
        let flag = |key: &str| said[key].as_bool().unwrap_or(false);
        let number = |at: usize| said["value"][at].as_f64();
        Says {
            role: text("role"),
            level: said["level"].as_u64().unwrap_or(0) as usize,
            press: flag("press"),
            keys: flag("keys"),
            disabled: flag("disabled"),
            hidden: flag("hidden"),
            through: said["through"].as_bool(),
            select: said["select"].as_bool(),
            drag: said["drag"] == true,
            menu: flag("menu"),
            layer: flag("layer"),
            modal: flag("modal"),
            tabindex: said["tabindex"].as_i64(),
            vertical: flag("vertical"),
            window: said["window"]
                .as_i64()
                .and_then(|id| i32::try_from(id).ok()),
            label: text("label"),
            id: text("id"),
            labelled_by: text("labelledby"),
            described_by: text("describedby"),
            names: text("for"),
            active: text("active"),
            checked: match said["checked"].as_str() {
                Some("true") => Some(Toggled::True),
                Some("false") => Some(Toggled::False),
                Some("mixed") => Some(Toggled::Mixed),
                _ => None,
            },
            expanded: said["expanded"].as_bool(),
            selected: said["selected"].as_bool(),
            value: number(0).and_then(|now| Some([now, number(1)?, number(2)?])),
            live: match said["live"].as_str() {
                Some("polite") => Some(Live::Polite),
                Some("assertive") => Some(Live::Assertive),
                _ => None,
            },
        }
    }

    /// ARIA's roles that a view may have, as accesskit names them.
    fn role(&self) -> Option<Role> {
        Some(match self.role.as_str() {
            "alert" => Role::Alert,
            "alertdialog" => Role::AlertDialog,
            "article" => Role::Article,
            "banner" => Role::Banner,
            "button" => Role::Button,
            "checkbox" => Role::CheckBox,
            "combobox" => Role::ComboBox,
            "complementary" => Role::Complementary,
            "contentinfo" => Role::ContentInfo,
            "dialog" => Role::Dialog,
            "figure" => Role::Figure,
            "form" => Role::Form,
            "group" => Role::Group,
            "heading" => Role::Heading,
            "img" | "image" => Role::Image,
            "link" => Role::Link,
            "list" => Role::List,
            "listbox" => Role::ListBox,
            "listitem" => Role::ListItem,
            "log" => Role::Log,
            "main" => Role::Main,
            "menu" => Role::Menu,
            "menubar" => Role::MenuBar,
            "menuitem" => Role::MenuItem,
            "menuitemcheckbox" => Role::MenuItemCheckBox,
            "menuitemradio" => Role::MenuItemRadio,
            "navigation" => Role::Navigation,
            "option" => Role::ListBoxOption,
            "progressbar" => Role::ProgressIndicator,
            "radio" => Role::RadioButton,
            "radiogroup" => Role::RadioGroup,
            "region" => Role::Region,
            "search" => Role::Search,
            "separator" => Role::Splitter,
            "slider" => Role::Slider,
            "status" => Role::Status,
            "switch" => Role::Switch,
            "tab" => Role::Tab,
            "table" => Role::Table,
            "row" => Role::Row,
            "cell" => Role::Cell,
            "columnheader" => Role::ColumnHeader,
            "rowheader" => Role::RowHeader,
            "tablist" => Role::TabList,
            "tabpanel" => Role::TabPanel,
            "toolbar" => Role::Toolbar,
            "tooltip" => Role::Tooltip,
            _ => return None,
        })
    }
}

/// Named by what they hold, which is then not read a second time.
const fn named_by_content(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::CheckBox
            | Role::Heading
            | Role::Link
            | Role::ListBoxOption
            | Role::MenuItem
            | Role::MenuItemCheckBox
            | Role::MenuItemRadio
            | Role::RadioButton
            | Role::Switch
            | Role::Tab
            | Role::Tooltip
    )
}

const WINDOW: NodeId = NodeId(0);

const fn node_of(tag: i32) -> NodeId {
    NodeId(tag as u32 as u64)
}

/// A line of a field's text.
const fn line_of(tag: i32, line: usize) -> NodeId {
    NodeId(((line as u64 + 1) << 32) | tag as u32 as u64)
}

/// A field's menu, then its items: numbers no view has.
const MENU: NodeId = NodeId(1);

const fn item_of(index: usize) -> NodeId {
    NodeId(MENU.0 + 1 + index as u64)
}

/// The item of the open menu a node is.
pub fn menu_item_of(node: NodeId, menu: &Menu) -> Option<usize> {
    let count = menu.open_ones().iter().map(|menu| menu.items.len()).sum();
    (0..count).find(|index| item_of(*index) == node)
}

/// The menu bar and its titles: numbers no view has, after the menus'.
const BAR: NodeId = NodeId(1 << 20);

const fn title_node(index: usize) -> NodeId {
    NodeId(BAR.0 + 1 + index as u64)
}

/// The title of the menu bar's a node is.
pub fn title_of(node: NodeId) -> Option<usize> {
    let index = node.0.checked_sub(BAR.0 + 1)?;
    (index < 1 << 16).then_some(index as usize)
}

/// The view a node is, or is a line of; and which line.
pub fn view_of(node: NodeId) -> Option<(i32, Option<usize>)> {
    let tag = node.0 as u32 as i32;
    let line = (node.0 >> 32).checked_sub(1).map(|line| line as usize);
    (tag != 0).then_some((tag, line))
}

/// What a view and those it holds say, in reading order.
fn text_in(scene: &Scene, tag: i32, out: &mut Vec<String>) {
    let Some(view) = scene.views.get(&tag) else {
        return;
    };
    let says = view.says.as_deref();
    if !view.animated.visible || says.is_some_and(|says| says.hidden) {
        return;
    }
    if let Some(says) = says.filter(|says| !says.label.is_empty()) {
        return out.push(says.label.clone());
    }
    let own = match view.kind {
        // What it holds are some of its words.
        Kind::Text | Kind::Run => return out.push(view.plain()),
        Kind::Image => view
            .image
            .as_ref()
            .map_or_else(String::new, |i| i.alt.clone()),
        _ => String::new(),
    };
    if !own.is_empty() {
        out.push(own);
    }
    for child in &view.children {
        text_in(scene, *child, out);
    }
}

fn content(scene: &Scene, tag: i32) -> String {
    let mut out = Vec::new();
    text_in(scene, tag, &mut out);
    out.join(" ")
}

struct Builder<'a> {
    scene: &'a mut Scene,
    ids: HashMap<String, i32>,
    /// `<label for>`: the label of each id.
    labels: HashMap<String, i32>,
    nodes: Vec<(NodeId, Node)>,
    /// The focused view was met.
    focused: bool,
}

/// A box of a view's own space (x, y, width, height) in the window.
fn bounds(place: kurbo::Affine, [x, y, w, h]: [f64; 4]) -> Rect {
    let shown = place.transform_rect_bbox(kurbo::Rect::new(x, y, x + w, y + h));
    Rect::new(shown.x0, shown.y0, shown.x1, shown.y1)
}

impl Builder<'_> {
    /// The text of the elements an `aria-labelledby` lists.
    fn named(&self, ids: &str) -> String {
        let texts = ids
            .split_whitespace()
            .filter_map(|id| self.ids.get(id))
            .map(|tag| content(self.scene, *tag));
        texts.collect::<Vec<_>>().join(" ")
    }

    /// Nodes for `tag` and what it holds, those directly under its parent in
    /// `out`. `place`: from its parent's content to the window, in dp.
    fn add(&mut self, tag: i32, place: kurbo::Affine, out: &mut Vec<NodeId>) {
        let Some(view) = self.scene.views.get(&tag) else {
            return;
        };
        let says = view.says.as_deref().cloned();
        let none = Says::default();
        let said = says.as_ref().unwrap_or(&none);
        if !view.animated.visible || said.hidden {
            return;
        }
        let [_, _, w, h] = view.frame.map(f64::from);
        let place = view.place(place);
        let content_at = place * kurbo::Affine::translate((0.0, -f64::from(view.scroll)));
        let (kind, scroll) = (view.kind, f64::from(view.scroll));
        let children = view.children.clone();

        // `hidden` lays a view and all it holds out in no space.
        let laid_out = w > 0.0 || h > 0.0;
        let Some(role) = role_of(view, said).filter(|_| laid_out) else {
            for child in children {
                self.add(child, content_at, out);
            }
            return;
        };
        let mut node = Node::new(role);
        node.set_bounds(bounds(place, [0.0, 0.0, w, h]));
        let label = if !said.labelled_by.is_empty() {
            self.named(&said.labelled_by)
        } else if !said.label.is_empty() {
            said.label.clone()
        } else if let Some(label) = self.labels.get(&said.id).filter(|_| !said.id.is_empty()) {
            content(self.scene, *label)
        } else if named_by_content(role) || matches!(role, Role::Image) {
            content(self.scene, tag)
        } else {
            String::new()
        };
        describe(&mut node, said);
        if !said.described_by.is_empty() {
            node.set_description(self.named(&said.described_by));
        }
        if self.scene.focusable(tag) {
            node.add_action(Action::Focus);
            node.add_action(Action::ScrollIntoView);
        }

        let mut inside = Vec::new();
        match kind {
            _ if role == Role::ComboBox => node.set_value(content(self.scene, tag)),
            Kind::Text if role == Role::Label => node.set_value(content(self.scene, tag)),
            Kind::Input => inside = self.field(&mut node, tag, place),
            Kind::Scroll => {
                let range = f64::from(self.scene.scroll_range(tag));
                node.set_scroll_y(scroll);
                node.set_scroll_y_min(0.0);
                node.set_scroll_y_max(range);
                node.set_clips_children();
                if scroll < range {
                    node.add_action(Action::ScrollDown);
                }
                if scroll > 0.0 {
                    node.add_action(Action::ScrollUp);
                }
            }
            _ => {}
        }
        // What named it is not read again; what can be reached in it is.
        if !named_by_content(role) || self.scene.holds_focusable(tag) {
            for child in children {
                self.add(child, content_at, &mut inside);
            }
        }
        if !label.is_empty() {
            node.set_label(label);
        }
        node.set_children(inside);
        self.focused |= self.scene.focus == Some(tag);
        out.push(node_of(tag));
        self.nodes.push((node_of(tag), node));
    }

    /// A field's text: a run per line, and the selection in them.
    fn field(&mut self, node: &mut Node, tag: i32, place: kurbo::Affine) -> Vec<NodeId> {
        let Some(view) = self.scene.views.get_mut(&tag) else {
            return Vec::new();
        };
        let [_, _, w, h] = view.frame;
        let Some(field) = view.field.as_deref_mut() else {
            return Vec::new();
        };
        field.arrange(w, h);
        let hint = field.hint();
        if !hint.is_empty() {
            node.set_placeholder(hint);
        }
        if field.editable {
            node.add_action(Action::SetValue);
            node.add_action(Action::ReplaceSelectedText);
            node.add_action(Action::SetTextSelection);
        } else {
            node.set_disabled();
        }
        let lines = field.lines();
        let at = |byte: usize| {
            let line = lines
                .iter()
                .position(|line| byte < line.range.end)
                .unwrap_or(lines.len() - 1);
            TextPosition {
                node: line_of(tag, line),
                character_index: lines[line].character_at(byte),
            }
        };
        let (anchor, focus) = field.selection();
        node.set_text_selection(TextSelection {
            anchor: at(anchor),
            focus: at(focus),
        });
        let mut ids = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let mut run = Node::new(Role::TextRun);
            run.set_bounds(bounds(place, line.area.map(f64::from)));
            run.set_value(line.text.clone());
            run.set_character_lengths(line.lengths.clone());
            run.set_word_starts(line.words.clone());
            if let Some((positions, widths)) = &line.places {
                run.set_text_direction(accesskit::TextDirection::LeftToRight);
                run.set_character_positions(positions.clone());
                run.set_character_widths(widths.clone());
            }
            let id = line_of(tag, index);
            ids.push(id);
            self.nodes.push((id, run));
        }
        ids
    }
}

/// None for a view nobody needs to know about.
fn role_of(view: &View, says: &Says) -> Option<Role> {
    let labelled = !says.label.is_empty() || !says.labelled_by.is_empty();
    if let Some(field) = &view.field {
        return Some(if field.is_secret() {
            Role::PasswordInput
        } else if field.multiline {
            Role::MultilineTextInput
        } else {
            Role::TextInput
        });
    }
    let own = match view.kind {
        Kind::Scroll => Role::ScrollView,
        Kind::Image if labelled || view.image.as_ref().is_some_and(|i| !i.alt.is_empty()) => {
            Role::Image
        }
        Kind::Vector if labelled => Role::Image,
        Kind::Text => Role::Label,
        _ if labelled || says.live.is_some() => Role::Group,
        _ => Role::GenericContainer,
    };
    let presentational = matches!(says.role.as_str(), "none" | "presentation");
    match says.role() {
        Some(role) => Some(role),
        None if says.press => Some(Role::Button),
        None if own == Role::GenericContainer || (presentational && own != Role::Label) => None,
        None => Some(own),
    }
}

fn describe(node: &mut Node, says: &Says) {
    // Disabled too, when it does nothing: AT-SPI's clients keep what a view
    // could do when they first met it.
    if says.press {
        node.add_action(Action::Click);
    }
    if says.disabled {
        node.set_disabled();
    }
    if says.modal {
        node.set_modal();
    }
    if says.level > 0 {
        node.set_level(says.level);
    }
    if let Some(checked) = says.checked {
        node.set_toggled(checked);
    }
    if let Some(expanded) = says.expanded {
        node.set_expanded(expanded);
    }
    if let Some(selected) = says.selected {
        node.set_selected(selected);
    }
    if let Some([now, least, most]) = says.value {
        node.set_numeric_value(now);
        node.set_min_numeric_value(least);
        node.set_max_numeric_value(most);
    }
    if let Some(live) = says.live {
        node.set_live(live);
    }
}

/// The open menus, each held by the item that opened it.
fn tell_menu(menu: &Menu, nodes: &mut Vec<(NodeId, Node)>) {
    let mut before = 0;
    // The first is the window's.
    let mut held_by = None;
    for menu in menu.open_ones() {
        let [x, y, w, h] = menu.area.map(f64::from);
        let inside: Vec<_> = (before..before + menu.items.len()).map(item_of).collect();
        let mut node = Node::new(Role::Menu);
        node.set_bounds(Rect::new(x, y, x + w, y + h));
        node.set_children(inside);
        node.add_action(Action::Focus);
        let id = held_by.map_or(MENU, |at: usize| NodeId((1 << 21) + at as u64));
        nodes.push((id, node));
        let mut next = None;
        for (index, item) in menu.items.iter().enumerate() {
            let (entry, at) = (&item.entry, before + index);
            let top = y + f64::from(item.top);
            let mut node = Node::new(if entry.checked.is_some() {
                Role::MenuItemCheckBox
            } else {
                Role::MenuItem
            });
            node.set_label(entry.label.as_str());
            node.set_bounds(Rect::new(x, top, x + w, top + f64::from(Menu::ROW)));
            node.add_action(Action::Click);
            node.add_action(Action::Focus);
            if let Some(checked) = entry.checked {
                node.set_toggled(Toggled::from(checked));
            }
            if entry.act == Act::More {
                let open = menu.child.is_some() && menu.chosen == Some(index);
                node.set_expanded(open);
                if open {
                    node.set_children(vec![NodeId((1 << 21) + at as u64)]);
                    next = Some(at);
                }
            }
            if !entry.enabled {
                node.set_disabled();
            }
            nodes.push((item_of(at), node));
        }
        held_by = next;
        before += menu.items.len();
    }
}

fn tell_bar(bar: &Bar, nodes: &mut Vec<(NodeId, Node)>) {
    let top = -f64::from(menubar::HEIGHT);
    let mut node = Node::new(Role::MenuBar);
    let last = bar.titles.last().map_or(0.0, |t| t.left + t.width);
    node.set_bounds(Rect::new(0.0, top, f64::from(last), 0.0));
    node.set_children((0..bar.titles.len()).map(title_node).collect::<Vec<_>>());
    nodes.push((BAR, node));
    for (index, title) in bar.titles.iter().enumerate() {
        let (left, width) = (f64::from(title.left), f64::from(title.width));
        let mut node = Node::new(Role::MenuItem);
        node.set_label(title.label.as_str());
        node.set_bounds(Rect::new(left, top, left + width, 0.0));
        node.add_action(Action::Click);
        node.set_expanded(bar.open == Some(index));
        nodes.push((title_node(index), node));
    }
}

/// A window's whole tree. `menu`: the open one. `bar`: the menu bar it shows.
/// `place`: from the app's dp to the window's px.
pub fn tree(
    scene: &mut Scene,
    menu: Option<&Menu>,
    bar: Option<&Bar>,
    title: &str,
    place: kurbo::Affine,
) -> TreeUpdate {
    let (mut ids, mut labels) = (HashMap::new(), HashMap::new());
    for (tag, view) in &scene.views {
        if let Some(says) = &view.says {
            for (key, map) in [(&says.id, &mut ids), (&says.names, &mut labels)] {
                if !key.is_empty() {
                    map.insert(key.clone(), *tag);
                }
            }
        }
    }
    let root = scene.root;
    let mut builder = Builder {
        scene,
        ids,
        labels,
        nodes: Vec::new(),
        focused: false,
    };
    let mut children = Vec::new();
    if let Some(root) = root {
        builder.add(root, kurbo::Affine::IDENTITY, &mut children);
    }
    let focus = builder.scene.focus.filter(|_| builder.focused);
    // A list's button keeps the keyboard: the reader is told of the choice.
    let active = focus.and_then(|tag| {
        let says = builder.scene.views.get(&tag)?.says.as_ref()?;
        let at = node_of(*builder.ids.get(&says.active)?);
        builder.nodes.iter().any(|(id, _)| *id == at).then_some(at)
    });
    let mut window = Node::new(Role::Window);
    window.set_label(title);
    window.set_transform(Affine::new(place.as_coeffs()));
    let mut nodes = builder.nodes;
    let mut focus = active.or(focus.map(node_of)).unwrap_or(WINDOW);
    if let Some(menu) = menu {
        children.push(MENU);
        focus = menu.chosen_of_all().map_or(MENU, item_of);
        tell_menu(menu, &mut nodes);
    }
    if let Some(bar) = bar {
        children.insert(0, BAR);
        tell_bar(bar, &mut nodes);
    }
    window.set_children(children);
    nodes.push((WINDOW, window));
    let mut info = TreeInfo::new(WINDOW);
    info.toolkit_name = Some("orbit".to_owned());
    TreeUpdate {
        nodes,
        tree: Some(info),
        tree_id: TreeId::ROOT,
        focus,
    }
}

#[cfg(test)]
mod tests;
