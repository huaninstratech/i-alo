use zalo_rust::gui::{
    resolve_ui_font, segoe_ui_regular_candidates, ui_font_label, ui_font_options, UiFont,
};

#[test]
fn default_font_uses_bundled_inter() {
    for is_windows in [true, false] {
        for choice in ["", "default", " Default "] {
            assert_eq!(
                resolve_ui_font(choice, is_windows),
                UiFont::Inter,
                "Default UI font matches Antigravity's Inter across platforms"
            );
        }
    }
}

#[test]
fn stored_choices_keep_their_meaning_on_every_platform() {
    for is_windows in [true, false] {
        assert_eq!(resolve_ui_font("inter", is_windows), UiFont::Inter);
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
    assert_eq!(ui_font_label("inter", true), "Inter");
    assert_eq!(
        ui_font_label("segoe_ui", true),
        "Segoe UI (mảnh, giống Zalo)"
    );
    assert_eq!(ui_font_label("be_vietnam_pro", false), "Be Vietnam Pro");
    assert_eq!(ui_font_label("D:/fonts/My.ttf", true), "Tuỳ chỉnh");
}

#[test]
fn windows_segoe_ui_prefers_semilight_before_regular() {
    let candidates = segoe_ui_regular_candidates();
    assert_eq!(candidates[0], "segoeuisl.ttf");
    assert_eq!(candidates[1], "segoeui.ttf");
}

fn read_u16_be(data: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([data[off], data[off + 1]])
}

fn read_u32_be(data: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

fn find_cmap_slice(ttf: &[u8]) -> &[u8] {
    let num_tables = read_u16_be(ttf, 4) as usize;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &ttf[rec..rec + 4] == b"cmap" {
            let off = read_u32_be(ttf, rec + 8) as usize;
            let len = read_u32_be(ttf, rec + 12) as usize;
            return &ttf[off..off + len];
        }
    }
    panic!("cmap table missing in font");
}

fn lookup_subtable_gid(cmap: &[u8], sub_off: usize, cp: u32) -> u16 {
    let fmt = read_u16_be(cmap, sub_off);
    match fmt {
        4 => {
            if cp > 0xFFFF {
                return 0;
            }
            let cp16 = cp as u16;
            let seg_count = (read_u16_be(cmap, sub_off + 6) / 2) as usize;
            let end_base = sub_off + 14;
            let start_base = sub_off + 16 + seg_count * 2;
            let delta_base = sub_off + 16 + seg_count * 4;
            let iro_base = sub_off + 16 + seg_count * 6;
            for i in 0..seg_count {
                let end_c = read_u16_be(cmap, end_base + i * 2);
                let start_c = read_u16_be(cmap, start_base + i * 2);
                if cp16 < start_c || cp16 > end_c || (start_c == 0xFFFF && end_c == 0xFFFF) {
                    continue;
                }
                let delta = read_u16_be(cmap, delta_base + i * 2) as i16 as i32;
                let iro = read_u16_be(cmap, iro_base + i * 2);
                if iro == 0 {
                    return ((cp16 as i32 + delta) & 0xFFFF) as u16;
                }
                let glyph_addr = iro_base + i * 2 + iro as usize + (cp16 - start_c) as usize * 2;
                let gid = read_u16_be(cmap, glyph_addr);
                return if gid == 0 {
                    0
                } else {
                    ((gid as i32 + delta) & 0xFFFF) as u16
                };
            }
            0
        }
        12 => {
            let num_groups = read_u32_be(cmap, sub_off + 12) as usize;
            let base = sub_off + 16;
            for i in 0..num_groups {
                let g = base + i * 12;
                let start_c = read_u32_be(cmap, g);
                let end_c = read_u32_be(cmap, g + 4);
                let start_gid = read_u32_be(cmap, g + 8);
                if cp >= start_c && cp <= end_c {
                    return (start_gid + (cp - start_c)) as u16;
                }
            }
            0
        }
        other => panic!("unexpected cmap format {other}"),
    }
}

#[test]
fn inter_fonts_do_not_shadow_lucide_pua_codepoints() {
    let fonts = [
        (
            "Inter-Light.ttf",
            include_bytes!("../src/assets/fonts/Inter-Light.ttf").as_slice(),
        ),
        (
            "Inter-Medium.ttf",
            include_bytes!("../src/assets/fonts/Inter-Medium.ttf").as_slice(),
        ),
    ];
    let critical_lucide = [
        ("MIC", 0xE118u32),
        ("SEARCH", 0xE151),
        ("REFRESH", 0xE145),
        ("PHONE", 0xE133),
        ("PAPERCLIP", 0xE12D),
        ("SETTINGS", 0xE154),
        ("CLOUD", 0xE088),
        ("BELL", 0xE059),
        ("CHECK", 0xE06C),
        ("GLOBE", 0xE0E8),
    ];
    let viet_samples = ['ă', 'â', 'đ', 'ê', 'ô', 'ơ', 'ư', 'ệ', 'ừ', 'Ả', 'Đ', 'Ư'];

    for (name, bytes) in fonts {
        let cmap = find_cmap_slice(bytes);
        let num_subtables = read_u16_be(cmap, 2) as usize;
        assert!(num_subtables > 0, "{name} has no cmap subtables");
        for idx in 0..num_subtables {
            let sub_off = read_u32_be(cmap, 4 + idx * 8 + 4) as usize;
            for (icon, cp) in critical_lucide {
                assert_eq!(
                    lookup_subtable_gid(cmap, sub_off, cp),
                    0,
                    "{name} subtable {idx} shadows Lucide {icon} (U+{cp:04X})"
                );
            }
            for cp in 0xE000u32..=0xF8FF {
                assert_eq!(
                    lookup_subtable_gid(cmap, sub_off, cp),
                    0,
                    "{name} subtable {idx} still maps PUA U+{cp:04X}"
                );
            }
            for ch in viet_samples {
                assert_ne!(
                    lookup_subtable_gid(cmap, sub_off, ch as u32),
                    0,
                    "{name} subtable {idx} missing Vietnamese glyph '{ch}'"
                );
            }
        }
    }
}
