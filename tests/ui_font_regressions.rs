use zalo_rust::gui::{resolve_ui_font, ui_font_label, ui_font_options, UiFont};

#[test]
fn default_font_follows_the_platform() {
    for choice in ["", "default", " Default "] {
        assert_eq!(
            resolve_ui_font(choice, true),
            UiFont::SegoeUi,
            "Windows uses the face Zalo PC uses"
        );
        assert_eq!(resolve_ui_font(choice, false), UiFont::BeVietnamPro);
    }
}

#[test]
fn stored_choices_keep_their_meaning_on_every_platform() {
    for is_windows in [true, false] {
        assert_eq!(resolve_ui_font("segoe_ui", is_windows), UiFont::SegoeUi);
        assert_eq!(resolve_ui_font("segoe", is_windows), UiFont::SegoeUi);
        assert_eq!(
            resolve_ui_font("be_vietnam_pro", is_windows),
            UiFont::BeVietnamPro
        );
        assert_eq!(resolve_ui_font("open_sans", is_windows), UiFont::OpenSans);
        assert_eq!(resolve_ui_font("arial", is_windows), UiFont::Arial);
        assert_eq!(resolve_ui_font("tahoma", is_windows), UiFont::Tahoma);
        assert_eq!(
            resolve_ui_font("D:/fonts/My.ttf", is_windows),
            UiFont::Custom
        );
    }
}

#[test]
fn offered_options_have_distinct_fonts_and_matching_labels() {
    for is_windows in [true, false] {
        let options = ui_font_options(is_windows);
        assert_eq!(options[0].0, "default");
        let fonts: Vec<UiFont> = options
            .iter()
            .map(|(value, _)| resolve_ui_font(value, is_windows))
            .collect();
        for (i, (value, label)) in options.iter().enumerate() {
            assert_eq!(ui_font_label(value, is_windows), *label);
            assert_ne!(fonts[i], UiFont::Custom, "{value} is a known font");
            assert!(
                !fonts[..i].contains(&fonts[i]),
                "{value} repeats the typeface of an earlier option"
            );
        }
        assert_eq!(ui_font_label("", is_windows), options[0].1);
    }
}

#[test]
fn stored_values_outside_the_list_still_get_a_true_label() {
    assert_eq!(ui_font_label("segoe_ui", true), "Segoe UI");
    assert_eq!(ui_font_label("be_vietnam_pro", false), "Be Vietnam Pro");
    assert_eq!(ui_font_label("D:/fonts/My.ttf", true), "Tuỳ chỉnh");
}
