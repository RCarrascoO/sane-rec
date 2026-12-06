use super::*;

fn rgb(c: slint::Color) -> (u8, u8, u8) { (c.red(), c.green(), c.blue()) }

fn hex_argb(r: u8, g: u8, b: u8) -> slint::Color { slint::Color::from_argb_u8(255, r, g, b) }

pub(crate) fn assert_all_seven_themes_snapshot(ui: &crate::AppWindow) {
    let theme = ui.global::<crate::Theme>();

    let cases: &[(&str, slint::Color, slint::Color, slint::Color, slint::Color, slint::Color, f32, f32, f32, f32)] = &[
        ("dark", hex_argb(0x15, 0x14, 0x19), hex_argb(0x1E, 0x1C, 0x24), hex_argb(0xF2, 0xED, 0xE4), hex_argb(0xF2, 0xED, 0xE4), hex_argb(0x84, 0xD9, 0xA6), 18.0, 16.0, 999.0, 1.0),
        ("light", hex_argb(0xF5, 0xF2, 0xEB), hex_argb(0xFF, 0xFF, 0xFF), hex_argb(0x5B, 0x33, 0x89), hex_argb(0x1E, 0x1B, 0x24), hex_argb(0x26, 0x6E, 0x47), 18.0, 16.0, 999.0, 1.0),
        ("pixel-og", hex_argb(0x13, 0x11, 0x18), hex_argb(0x21, 0x1E, 0x29), hex_argb(0xD5, 0xC1, 0xFF), hex_argb(0xE6, 0xE0, 0xE9), hex_argb(0xA6, 0xF2, 0xC5), 26.0, 22.0, 999.0, 0.0),
        ("pixel-og-light", hex_argb(0xFA, 0xF6, 0xFF), hex_argb(0xEA, 0xE2, 0xF3), hex_argb(0x67, 0x50, 0xA4), hex_argb(0x1D, 0x1B, 0x20), hex_argb(0x14, 0x6C, 0x43), 26.0, 22.0, 999.0, 0.0),
        ("oled", hex_argb(0x00, 0x00, 0x00), hex_argb(0x0D, 0x0C, 0x12), hex_argb(0xD5, 0xC1, 0xFF), hex_argb(0xFF, 0xFF, 0xFF), hex_argb(0xA6, 0xF2, 0xC5), 26.0, 22.0, 999.0, 0.0),
        ("minecraft", hex_argb(0x1B, 0x14, 0x10), hex_argb(0x26, 0x26, 0x28), hex_argb(0x73, 0x46, 0xE8), hex_argb(0xFF, 0xFF, 0xFF), hex_argb(0x3C, 0x85, 0x27), 0.0, 0.0, 0.0, 2.0),
        ("fortnite", hex_argb(0x06, 0x13, 0x36), hex_argb(0x14, 0x2C, 0x62), hex_argb(0xCF, 0xE3, 0xFF), hex_argb(0xFF, 0xFF, 0xFF), hex_argb(0x4D, 0xF3, 0xA3), 14.0, 12.0, 10.0, 1.0),
        ("rutaahorro", hex_argb(0xFD, 0xFB, 0xF7), hex_argb(0xFF, 0xFF, 0xFF), hex_argb(0x5E, 0x72, 0x50), hex_argb(0x2A, 0x33, 0x24), hex_argb(0x5E, 0x72, 0x50), 18.0, 14.0, 999.0, 1.0),
        ("rutaahorro-dark", hex_argb(0x16, 0x1A, 0x14), hex_argb(0x1E, 0x24, 0x1C), hex_argb(0x7C, 0x98, 0x69), hex_argb(0xF2, 0xEF, 0xE9), hex_argb(0x84, 0xA9, 0x6E), 18.0, 14.0, 999.0, 1.0),
    ];

    for (name, surface, container, primary, on_surface, mint, r_card, r_tile, r_btn, border) in cases {
        theme.set_performance_mode(false);
        theme.set_active_theme((*name).into());
        assert_eq!(rgb(theme.get_surface()), rgb(*surface));
        assert_eq!(rgb(theme.get_surface_container()), rgb(*container));
        assert_eq!(rgb(theme.get_primary()), rgb(*primary));
        assert_eq!(rgb(theme.get_on_surface()), rgb(*on_surface));
        assert_eq!(rgb(theme.get_mint()), rgb(*mint));
        assert_eq!(theme.get_r_card(), *r_card);
        assert_eq!(theme.get_r_tile(), *r_tile);
        assert_eq!(theme.get_r_btn(), *r_btn);
        assert_eq!(theme.get_v4_border_card_w(), *border);
    }

    theme.set_performance_mode(true);
    theme.set_active_theme("dark".into());
    assert_eq!(theme.get_performance_mode(), true);
    assert_eq!(rgb(theme.get_surface()), (0x0E, 0x0E, 0x10));
    assert_eq!(rgb(theme.get_primary()), (0x9F, 0xB4, 0xD9));
    assert_eq!(theme.get_r_card(), 4.0);
    assert_eq!(theme.get_r_btn(), 4.0);
}
