use accesskit_consumer::Tree;
use orbit_host::Host;
use serde_json::json;

use super::*;

/// The scene of a batch of commits, laid out in 400 × 800.
fn scene(ops: &str) -> Scene {
    let (mut host, mut scene, mut out) = (Host::default(), Scene::default(), Vec::new());
    host.commit(ops.as_bytes(), &mut out).unwrap();
    scene.apply(&out).unwrap();
    scene
}

/// The tree as a platform's adapter reads it, which panics on a broken one.
fn told(scene: &mut Scene) -> (Tree, TreeUpdate) {
    let update = tree(scene, None, None, "app", crate::paint::from_top(2.0, 0.0));
    (Tree::new(update.clone(), true), update)
}

fn node(update: &TreeUpdate, tag: i32) -> &Node {
    let found = update.nodes.iter().find(|(id, _)| *id == node_of(tag));
    &found.unwrap_or_else(|| panic!("no node {tag}")).1
}

fn has(update: &TreeUpdate, tag: i32) -> bool {
    update.nodes.iter().any(|(id, _)| *id == node_of(tag))
}

const TEXT: &str =
    r#"["c",90,"RCTRawText",{"text":"Send it"}],["c",91,"RCTText",{}],["k",91,[90]]"#;

#[test]
fn a_button_is_named_by_its_text_which_is_read_once() {
    let mut scene = scene(&format!(
        r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{"paddingTop":10}}],
        ["c",3,"RCTView",{{"height":40,"semantics":{{"role":"button","press":true}}}}],{TEXT},
        ["k",3,[91]],["k",2,[3]],["k",1,[2]],["r",1]]"#
    ));
    scene.focus = Some(3);
    let (_, update) = told(&mut scene);
    let button = node(&update, 3);
    assert_eq!(
        (button.role(), button.label()),
        (Role::Button, Some("Send it"))
    );
    assert!(button.supports_action(Action::Click) && button.supports_action(Action::Focus));
    assert_eq!(button.bounds(), Some(Rect::new(0.0, 10.0, 400.0, 50.0)));
    // Neither its text, nor the views that say nothing.
    assert!(!has(&update, 91) && !has(&update, 1) && !has(&update, 2));
    assert_eq!(update.focus, node_of(3));
}

#[test]
fn a_disabled_button_takes_neither_press_nor_focus() {
    let mut scene = scene(
        r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"height":40,"semantics":
        {"role":"button","press":true,"disabled":true,"label":"No"}}],["k",1,[3]],["r",1]]"#,
    );
    let (_, update) = told(&mut scene);
    let button = node(&update, 3);
    assert!(button.is_disabled() && !button.supports_action(Action::Focus));
    assert!(scene.focusables().is_empty() && scene.disabled_at(10.0, 10.0));
}

#[test]
fn what_is_hidden_is_not_told() {
    let mut scene = scene(&format!(
        r#"[["c",1,"RCTView",{{"semantics":{{"hidden":true}}}}],{TEXT},["k",1,[91]],["r",1]]"#
    ));
    let (_, update) = told(&mut scene);
    assert_eq!(update.nodes.len(), 1);
}

#[test]
fn a_field_has_the_name_its_label_gives_and_its_text_by_lines() {
    let mut scene = scene(&format!(
        r#"[["c",1,"RCTView",{{}}],{TEXT},["u",91,{{"semantics":{{"for":"who"}}}}],
        ["c",4,"OrbitTextInput",{{"height":100,"multiline":true,"text":"né le\n5 mai","textVersion":0,
          "semantics":{{"id":"who"}}}}],["k",1,[91,4]],["r",1]]"#
    ));
    scene.field(4).unwrap().select(0, 7);
    let (tree, update) = told(&mut scene);
    let field = node(&update, 4);
    assert_eq!(field.role(), Role::MultilineTextInput);
    assert_eq!(field.label(), Some("Send it"));
    let line = |id: NodeId| &update.nodes.iter().find(|(at, _)| *at == id).unwrap().1;
    let lines: Vec<_> = field.children().iter().map(|id| line(*id)).collect();
    assert_eq!(lines.len(), 2);
    // The accent is one character of two bytes, the line break one too.
    assert_eq!(lines[0].value(), Some("né le\n"));
    assert_eq!(lines[0].character_lengths(), [1, 2, 1, 1, 1, 1]);
    assert_eq!(lines[0].word_starts(), [0, 3]);
    assert_eq!(lines[1].value(), Some("5 mai"));
    let selection = field.text_selection().unwrap();
    assert_eq!(selection.focus.node, line_of(4, 1));
    assert_eq!(selection.focus.character_index, 0);
    // And as a screen reader puts it back together.
    let read = tree.state().focus();
    assert!(read.is_some());
    assert_eq!(view_of(line_of(4, 1)), Some((4, Some(1))));
}

#[test]
fn a_password_is_told_as_dots() {
    let mut scene = scene(
        r#"[["c",1,"RCTView",{}],["c",4,"OrbitTextInput",{"height":40,"secure":true,
        "text":"hunter2","textVersion":0}],["k",1,[4]],["r",1]]"#,
    );
    let (_, update) = told(&mut scene);
    assert_eq!(node(&update, 4).role(), Role::PasswordInput);
    assert!(!format!("{update:?}").contains("hunter2"));
}

#[test]
fn an_empty_field_still_has_a_line_for_its_caret() {
    let mut scene = scene(
        r#"[["c",1,"RCTView",{}],["c",4,"OrbitTextInput",{"height":40,"text":"","textVersion":0}],
        ["k",1,[4]],["r",1]]"#,
    );
    let (_, update) = told(&mut scene);
    let caret = node(&update, 4).text_selection().unwrap().focus;
    assert_eq!((caret.node, caret.character_index), (line_of(4, 0), 0));
}

#[test]
fn an_open_modal_keeps_the_keyboard() {
    let press = r#"{"height":40,"semantics":{"press":true}}"#;
    let scene = scene(&format!(
        r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{press}],
        ["c",3,"RCTView",{{"semantics":{{"role":"dialog","modal":true}}}}],["c",4,"RCTView",{press}],
        ["c",5,"RCTView",{{"height":40,"semantics":{{"press":true,"tabindex":-1}}}}],
        ["k",3,[4,5]],["k",1,[2,3]],["r",1]]"#
    ));
    assert_eq!(scene.focusables(), [4]);
    // A click still reaches what Tab skips.
    assert!(scene.focusable(5));
}

#[test]
fn an_open_menu_has_the_keyboard() {
    let mut scene = scene(
        r#"[["c",1,"RCTView",{}],["c",40,"OrbitTextInput",{"height":40}],["k",1,[40]],["r",1]]"#,
    );
    scene.focus = Some(40);
    let field = scene.field(40).unwrap();
    let mut menu = Menu::open(40, field, (10.0, 20.0), 0.0, (400.0, 800.0), "en", None);
    let told = |scene: &mut Scene, menu: &Menu| {
        let update = tree(
            scene,
            Some(menu),
            None,
            "app",
            crate::paint::from_top(2.0, 0.0),
        );
        Tree::new(update.clone(), true);
        update
    };
    assert_eq!(told(&mut scene, &menu).focus, MENU);
    menu.end(false);
    let update = told(&mut scene, &menu);
    let chosen = &update.nodes.iter().find(|(id, _)| *id == update.focus);
    assert_eq!(chosen.unwrap().1.label(), Some("Paste"));
    assert_eq!(menu_item_of(update.focus, &menu), menu.chosen);
    assert_eq!(menu_item_of(node_of(40), &menu), None);
}

#[test]
fn what_takes_no_space_is_not_told() {
    let mut scene = scene(&format!(
        r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{"display":"none"}}],
        ["c",3,"RCTView",{{"height":40,"semantics":{{"role":"button","press":true}}}}],
        {TEXT},["c",92,"RCTRawText",{{"text":"Shown"}}],["c",93,"RCTText",{{}}],["k",93,[92]],
        ["k",2,[3,91]],["k",1,[2,93]],["r",1]]"#
    ));
    let (_, update) = told(&mut scene);
    assert!(!has(&update, 3) && !has(&update, 91));
    assert!(has(&update, 93));
}

#[test]
fn a_list_s_button_tells_what_it_shows_and_the_choice_it_is_on() {
    let ops = |active: &str| {
        format!(
            r#"[["c",1,"RCTView",{{}}],["c",3,"RCTView",{{"height":40,"semantics":{{"role":"combobox","press":true{active}}}}}],
            {TEXT},["k",3,[91]],["c",5,"RCTView",{{"height":20,"semantics":{{"role":"option","press":true,"id":"b"}}}}],
            ["k",1,[3,5]],["r",1]]"#
        )
    };
    for (active, focus) in [("", 3), (r#","active":"b""#, 5), (r#","active":"gone""#, 3)] {
        let mut scene = scene(&ops(active));
        scene.focus = Some(3);
        let (_, update) = told(&mut scene);
        assert_eq!(node(&update, 3).value(), Some("Send it"));
        assert_eq!(update.focus, node_of(focus));
    }
}

#[test]
fn a_link_is_told_in_its_sentence() {
    let mut scene = scene(
        r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{"width":200,"height":20}],["c",5,"RCTRawText",{"text":"See "}],
        ["c",7,"RCTVirtualText",{"semantics":{"role":"link","press":true}}],["c",9,"RCTRawText",{"text":"this"}],
        ["k",7,[9]],["k",3,[5,7]],["k",1,[3]],["r",1]]"#,
    );
    let (_, update) = told(&mut scene);
    assert_eq!(node(&update, 3).value(), Some("See this"));
    assert_eq!(node(&update, 3).children(), [node_of(7)]);
    let link = node(&update, 7);
    assert_eq!((link.role(), link.label()), (Role::Link, Some("this")));
    assert!(link.supports_action(Action::Click));
}

#[test]
fn tells_of_the_menu_bar_and_of_the_menu_an_item_opens() {
    let said = json!({ "menus": [
        { "label": "File", "items": [
            { "label": "Wrap", "id": 1, "checked": true },
            { "label": "Recent", "items": [{ "label": "a.txt", "id": 2 }] },
        ] },
    ] });
    let mut bar = Bar::read(&said, "en").unwrap().unwrap();
    bar.open = Some(0);
    let mut menu = bar.menu(0, &|_| true, (400.0, 600.0));
    menu.end(true);
    menu.enter();
    let place = crate::paint::from_top(1.0, 30.0);
    let update = tree(&mut Scene::default(), Some(&menu), Some(&bar), "app", place);
    let node = |id: NodeId| &update.nodes.iter().find(|(at, _)| *at == id).unwrap().1;
    assert_eq!(node(WINDOW).children(), [BAR, MENU]);
    let title = node(BAR).children()[0];
    assert_eq!(node(title).label(), Some("File"));
    assert_eq!((title_of(title), view_of(title).is_some()), (Some(0), true));
    let items = node(MENU).children();
    assert_eq!(node(items[0]).toggled(), Some(Toggled::True));
    let inner = node(items[1]).children()[0];
    let last = node(inner).children()[0];
    assert_eq!(node(last).label(), Some("a.txt"));
    assert_eq!(update.focus, last);
    assert_eq!(menu_item_of(last, &menu), Some(2));
}
