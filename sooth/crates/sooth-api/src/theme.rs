use egui::{Color32, Context, FontFamily, FontId, Shadow, Stroke, Visuals};

pub fn hairline(ctx: &Context) -> f32 {
    let pixels_per_point = ctx.pixels_per_point();
    pixels_per_point.floor().max(1.0) / pixels_per_point
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub window: Color32,
    pub surface: Color32,
    pub well: Color32,
    pub fill: Color32,
    pub fill_strong: Color32,
    pub separator: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub ink: Color32,
    pub on_ink: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub red: Color32,
    pub red_soft: Color32,
    pub green: Color32,
    pub orange: Color32,
    pub orange_soft: Color32,
    pub blue: Color32,
    pub purple: Color32,
    pub shadow: Color32,
    pub glass: Color32,
    pub glass_surface: Color32,
    pub rim: Color32,
    pub rim_outer: Color32,
    pub backdrop: Color32,
    pub code_bg: Color32,
}

pub const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

impl Palette {
    pub fn light() -> Self {
        let ink = rgb(0x18181B);
        let accent = rgb(0x1784C7);
        let red = rgb(0xE5484D);
        let green = rgb(0x2E9A66);
        let orange = rgb(0xB7791F);
        Self {
            dark: false,
            window: rgb(0xECECEE),
            surface: Color32::WHITE,
            well: rgb(0xF3F3F5),
            fill: tint(ink, 10),
            fill_strong: tint(ink, 18),
            separator: rgb(0xE6E6EA),
            text: rgb(0x111113),
            text_secondary: rgb(0x6E6E77),
            text_tertiary: rgb(0xA3A3AC),
            ink,
            on_ink: Color32::WHITE,
            accent,
            accent_soft: tint(accent, 26),
            red,
            red_soft: tint(red, 26),
            green,
            orange,
            orange_soft: tint(orange, 30),
            blue: accent,
            purple: rgb(0x7C5CC4),
            shadow: Color32::from_black_alpha(12),
            glass: rgb(0xF7F7F8),
            glass_surface: Color32::WHITE,
            rim: rgb(0xE4E4E8),
            rim_outer: Color32::TRANSPARENT,
            backdrop: Color32::from_black_alpha(70),
            code_bg: rgb(0xF4F4F6),
        }
    }

    pub fn dark() -> Self {
        let ink = rgb(0xF4F4F5);
        let accent = rgb(0x3DA5E0);
        let red = rgb(0xF2555A);
        let green = rgb(0x4CC38A);
        let orange = rgb(0xE8A93A);
        Self {
            dark: true,
            window: rgb(0x0B0B0D),
            surface: rgb(0x1A1A1D),
            well: rgb(0x222226),
            fill: Color32::from_white_alpha(10),
            fill_strong: Color32::from_white_alpha(20),
            separator: rgb(0x2C2C31),
            text: rgb(0xF4F4F5),
            text_secondary: rgb(0xA1A1AA),
            text_tertiary: rgb(0x6B6B74),
            ink,
            on_ink: rgb(0x111113),
            accent,
            accent_soft: tint(accent, 40),
            red,
            red_soft: tint(red, 40),
            green,
            orange,
            orange_soft: tint(orange, 40),
            blue: accent,
            purple: rgb(0xA58BE0),
            shadow: Color32::from_black_alpha(70),
            glass: rgb(0x141416),
            glass_surface: rgb(0x1A1A1D),
            rim: rgb(0x2C2C31),
            rim_outer: Color32::TRANSPARENT,
            backdrop: Color32::from_black_alpha(150),
            code_bg: rgb(0x222226),
        }
    }

    pub fn of(ctx: &Context) -> Self {
        if ctx.global_style().visuals.dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn tag_color(&self, seed: &str) -> Color32 {
        const LIGHT: [u32; 8] = [
            0xC8553D, 0x5B7FA6, 0x6E8F5A, 0xB08636, 0x8569A8, 0x3E8A86, 0xA85D7D, 0x7F7D7D,
        ];
        const DARK: [u32; 8] = [
            0xE07A62, 0x7FA2C9, 0x8DB079, 0xD2A858, 0xA58BC7, 0x5FB0AB, 0xC77F9E, 0xA8A5A4,
        ];
        let hash = seed
            .bytes()
            .fold(7u32, |acc, byte| acc.wrapping_mul(31).wrapping_add(byte as u32));
        let table = if self.dark { DARK } else { LIGHT };
        rgb(table[hash as usize % table.len()])
    }

    pub fn frosted(&self) -> Color32 {
        self.surface
    }

    pub fn selected(&self) -> Color32 {
        if self.dark { rgb(0x2A2A2F) } else { Color32::WHITE }
    }

    pub fn soft(&self, color: Color32) -> Color32 {
        tint(color, if self.dark { 46 } else { 30 })
    }

    pub fn card_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: self.shadow,
        }
    }

    pub fn lift_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: if self.dark {
                Color32::from_black_alpha(140)
            } else {
                Color32::from_black_alpha(40)
            },
        }
    }

    pub fn sheet_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 18],
            blur: 48,
            spread: 0,
            color: if self.dark {
                Color32::from_black_alpha(160)
            } else {
                Color32::from_black_alpha(50)
            },
        }
    }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn terminal(size: f32, bold: bool) -> FontId {
    FontId::new(
        size,
        FontFamily::Name(if bold { "terminal-bold" } else { "terminal" }.into()),
    )
}

pub fn mono_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("mono-medium".into()))
}

pub const DRAWING_FAMILIES: [&str; 7] = [
    "excalifont",
    "virgil",
    "nunito",
    "cascadia",
    "comic-shanns",
    "lilita",
    "liberation-sans",
];

pub fn drawing(name: &str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(name.into()))
}

pub fn icon_fill(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons-fill".into()))
}

#[cfg(feature = "host")]
pub fn install_fonts(ctx: &Context, extra: &[(String, Vec<u8>)]) {
    use egui::{FontData, FontDefinitions};
    let mut fonts = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 10] = [
        ("Inter-Regular", include_bytes!("../assets/Inter-Regular.ttf")),
        ("Inter-Medium", include_bytes!("../assets/Inter-Medium.ttf")),
        ("Inter-SemiBold", include_bytes!("../assets/Inter-SemiBold.ttf")),
        ("Manrope-Medium", include_bytes!("../assets/Manrope-Medium.ttf")),
        ("Manrope-SemiBold", include_bytes!("../assets/Manrope-SemiBold.ttf")),
        ("Manrope-Bold", include_bytes!("../assets/Manrope-Bold.ttf")),
        ("DMMono-Regular", include_bytes!("../assets/DMMono-Regular.ttf")),
        ("DMMono-Medium", include_bytes!("../assets/DMMono-Medium.ttf")),
        ("Phosphor", include_bytes!("../assets/Phosphor.ttf")),
        ("Phosphor-Fill", include_bytes!("../assets/Phosphor-Fill.ttf")),
    ];
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_string(), FontData::from_static(bytes).into());
    }
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let family = |primary: &str| {
        let mut list = vec![primary.to_string(), "Inter-Regular".to_string(), "Phosphor".to_string()];
        list.extend(fallback.iter().cloned());
        list
    };
    fonts.families.insert(FontFamily::Proportional, family("Inter-Regular"));
    for (name, face) in [
        ("medium", "Inter-Medium"),
        ("semibold", "Inter-SemiBold"),
        ("bold", "Inter-SemiBold"),
        ("display", "Inter-SemiBold"),
        ("mono-medium", "DMMono-Medium"),
    ] {
        fonts.families.insert(FontFamily::Name(name.into()), family(face));
    }
    fonts.families.insert(FontFamily::Monospace, family("DMMono-Regular"));
    for (name, face) in [("terminal", "DMMono-Regular"), ("terminal-bold", "DMMono-Medium")] {
        let mut list = vec![face.to_string()];
        if fonts.font_data.contains_key("Hack") {
            list.push("Hack".to_string());
        }
        for fallback in family("Inter-Regular") {
            if !list.contains(&fallback) {
                list.push(fallback);
            }
        }
        fonts.families.insert(FontFamily::Name(name.into()), list);
    }
    let drawing_faces: [(&str, &'static [u8]); 7] = [
        ("excalifont", include_bytes!("../assets/excalidraw/Excalifont.ttf")),
        ("virgil", include_bytes!("../assets/excalidraw/Virgil.ttf")),
        ("nunito", include_bytes!("../assets/excalidraw/Nunito.ttf")),
        ("cascadia", include_bytes!("../assets/excalidraw/Cascadia.ttf")),
        ("comic-shanns", include_bytes!("../assets/excalidraw/ComicShanns.ttf")),
        ("lilita", include_bytes!("../assets/excalidraw/Lilita.ttf")),
        ("liberation-sans", include_bytes!("../assets/excalidraw/Liberation.ttf")),
    ];
    for (name, bytes) in drawing_faces {
        let face = format!("Drawing-{name}");
        fonts
            .font_data
            .insert(face.clone(), FontData::from_static(bytes).into());
        fonts.families.insert(FontFamily::Name(name.into()), family(&face));
    }
    fonts.families.insert(
        FontFamily::Name("icons-fill".into()),
        vec!["Phosphor-Fill".to_string(), "Phosphor".to_string()],
    );
    for (name, bytes) in extra {
        fonts
            .font_data
            .insert(name.clone(), FontData::from_owned(bytes.clone()).into());
        fonts
            .families
            .insert(FontFamily::Name(name.as_str().into()), family(name));
    }
    ctx.set_fonts(fonts);
}

#[cfg(feature = "host")]
pub fn warm_fonts(ctx: &Context) {
    ctx.fonts_mut(|fonts| {
        for family in fonts.families() {
            fonts.has_glyph(&FontId::new(14.0, family), 'a');
        }
    });
}

pub fn apply(ctx: &Context, dark: bool) {
    let palette = if dark { Palette::dark() } else { Palette::light() };
    let mut visuals = if dark { Visuals::dark() } else { Visuals::light() };
    visuals.panel_fill = palette.window;
    visuals.window_fill = palette.surface;
    visuals.extreme_bg_color = if dark {
        Color32::from_rgb(0x11, 0x11, 0x11)
    } else {
        Color32::WHITE
    };
    visuals.faint_bg_color = palette.well;
    visuals.code_bg_color = palette.code_bg;
    visuals.window_stroke = Stroke::new(1.0, palette.separator);
    visuals.window_shadow = palette.sheet_shadow();
    visuals.popup_shadow = palette.lift_shadow();
    visuals.window_corner_radius = 18.into();
    visuals.menu_corner_radius = 12.into();
    visuals.hyperlink_color = palette.accent;
    visuals.selection.bg_fill = palette.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    visuals.text_cursor.stroke = Stroke::new(2.0, palette.accent);
    visuals.override_text_color = None;
    for (widget, fill) in [
        (&mut visuals.widgets.noninteractive, Color32::TRANSPARENT),
        (&mut visuals.widgets.inactive, palette.fill),
        (&mut visuals.widgets.hovered, palette.fill_strong),
        (&mut visuals.widgets.active, palette.fill_strong),
        (&mut visuals.widgets.open, palette.fill),
    ] {
        widget.corner_radius = 10.into();
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.expansion = 0.0;
    }
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.separator);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.rim);
    visuals.widgets.inactive.weak_bg_fill = palette.surface;
    visuals.widgets.hovered.weak_bg_fill = palette.well;
    visuals.widgets.open.weak_bg_fill = palette.well;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, palette.text);

    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 4.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 24.0;
        style.spacing.combo_height = 320.0;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.dormant_handle_opacity = 0.0;
        style.spacing.scroll.dormant_background_opacity = 0.0;
        style.interaction.selectable_labels = false;
        style.text_styles.insert(egui::TextStyle::Body, regular(13.5));
        style.text_styles.insert(egui::TextStyle::Button, regular(13.0));
        style.text_styles.insert(egui::TextStyle::Small, regular(11.5));
        style.text_styles.insert(egui::TextStyle::Heading, bold(22.0));
        style.text_styles.insert(egui::TextStyle::Monospace, mono(12.5));
    });
}

pub fn system_prefers_dark(ctx: &Context) -> bool {
    if let Some(theme) = ctx.system_theme() {
        return theme == egui::Theme::Dark;
    }
    let probes: [(&str, &[&str]); 2] = [
        ("xfconf-query", &["-c", "xsettings", "-p", "/Net/ThemeName"]),
        ("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]),
    ];
    probes.iter().any(|(program, args)| {
        std::process::Command::new(program)
            .args(*args)
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).to_lowercase().contains("dark"))
            .unwrap_or(false)
    })
}
