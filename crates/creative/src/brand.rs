//! Canonical identity and routing table for the 8 Aversum Creative apps.
//!
//! Every app uses a unique two-layer constructed name (etymology + PT/EN
//! linguistic assimilation) paired with a plain descriptor. Icon slugs match
//! `crates/rf-ui/src/icons.rs` directly.

use serde::{Deserialize, Serialize};

use crate::theme::Accent;

/// Suite display name.
pub const SUITE_NAME: &str = "Aversum";
/// Creative edition label.
pub const EDITION_NAME: &str = "Aversum Creative";
/// UI & desktop SDK name.
pub const KIT_NAME: &str = "Aversum Kit";
/// External 3D engine target name.
pub const ENGINE_NAME: &str = "Gravora Engine";
/// Hidden workspace metadata directory inside a studio project root.
pub const META_DIR: &str = ".aversum";

/// Stable identifiers for the 8 apps in the creative suite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppId {
    Skendor,
    Cromel,
    Glifora,
    Ondel,
    Kadrel,
    Plandra,
    Tablen,
    Ignera,
}

impl AppId {
    /// All creative apps in workflow order (orchestration -> craft -> AI).
    pub const ALL: [Self; 8] = [
        Self::Skendor,
        Self::Cromel,
        Self::Glifora,
        Self::Ondel,
        Self::Kadrel,
        Self::Plandra,
        Self::Tablen,
        Self::Ignera,
    ];

    /// Lowercase binary/CLI/config identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Skendor => "skendor",
            Self::Cromel => "cromel",
            Self::Glifora => "glifora",
            Self::Ondel => "ondel",
            Self::Kadrel => "kadrel",
            Self::Plandra => "plandra",
            Self::Tablen => "tablen",
            Self::Ignera => "ignera",
        }
    }

    /// Full display name (`<Constructed> <Descriptor>`).
    pub const fn title(self) -> &'static str {
        self.spec().title
    }

    /// Short constructed name without descriptor.
    pub const fn short_name(self) -> &'static str {
        self.spec().short_name
    }

    /// Functional descriptor in Portuguese.
    pub const fn subtitle(self) -> &'static str {
        self.spec().subtitle
    }

    /// Official RDA Design System accent for this app.
    pub const fn accent(self) -> Accent {
        self.spec().accent
    }

    /// Verified Lucide icon slug present in `crates/rf-ui/src/icons.rs`.
    pub const fn icon_slug(self) -> &'static str {
        self.spec().icon_slug
    }

    /// File extensions routed to this app by default (lowercase, without dot).
    pub const fn extensions(self) -> &'static [&'static str] {
        self.spec().extensions
    }

    /// Suggested default window dimensions `(width, height)` in logical pixels.
    pub const fn default_window(self) -> (f32, f32) {
        self.spec().default_window
    }

    /// Full metadata specification for this app.
    pub const fn spec(self) -> &'static AppSpec {
        spec(self)
    }

    /// Look up an app by its lowercase identifier.
    pub fn by_id(id: &str) -> Option<Self> {
        let lower = id.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|app| app.id() == lower)
    }

    /// Route a file path or extension to its owning creative app.
    pub fn for_extension(ext_or_path: &str) -> Option<Self> {
        let clean = ext_or_path.trim().to_ascii_lowercase();
        // Check compound suffixes first (e.g. ".scene.json", ".mat.json").
        for app in Self::ALL {
            for ext in app.extensions() {
                if clean == *ext || clean.ends_with(&format!(".{ext}")) {
                    return Some(app);
                }
            }
        }
        None
    }
}

/// Complete branding and routing descriptor for one creative app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppSpec {
    pub app: AppId,
    pub id: &'static str,
    pub short_name: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub accent: Accent,
    pub icon_slug: &'static str,
    pub extensions: &'static [&'static str],
    pub default_window: (f32, f32),
}

const SPECS: [AppSpec; 8] = [
    AppSpec {
        app: AppId::Skendor,
        id: "skendor",
        short_name: "Skendor",
        title: "Skendor Studio",
        subtitle: "Cena 3D, mundo, câmera e orquestração",
        accent: Accent::Primary,
        icon_slug: "layers",
        extensions: &["scene.json", "studio.json", "glb", "gltf"],
        default_window: (1280., 800.),
    },
    AppSpec {
        app: AppId::Cromel,
        id: "cromel",
        short_name: "Cromel",
        title: "Cromel Surface",
        subtitle: "Foto, pintura, texturas PBR e cor",
        accent: Accent::Lotus,
        icon_slug: "palette",
        extensions: &["mat.json", "surface.json", "exr", "hdr", "tga", "png", "bmp", "jpeg", "jpg", "webp"],
        default_window: (1180., 760.),
    },
    AppSpec {
        app: AppId::Glifora,
        id: "glifora",
        short_name: "Glifora",
        title: "Glifora Vector",
        subtitle: "Vetor, UI/HUD, ícones e tipografia",
        accent: Accent::Cobalt,
        icon_slug: "pen-tool",
        extensions: &["vec.json", "vector.json", "svg"],
        default_window: (1140., 740.),
    },
    AppSpec {
        app: AppId::Ondel,
        id: "ondel",
        short_name: "Ondel",
        title: "Ondel Audio",
        subtitle: "DAW, SFX, mixagem e trilha sonora",
        accent: Accent::Magma,
        icon_slug: "music",
        extensions: &["snd.json", "audio.json", "wav", "ogg", "flac"],
        default_window: (1160., 740.),
    },
    AppSpec {
        app: AppId::Kadrel,
        id: "kadrel",
        short_name: "Kadrel",
        title: "Kadrel Motion",
        subtitle: "Vídeo, cutscenes, VFX e legendas",
        accent: Accent::Aurora,
        icon_slug: "film",
        extensions: &["cut.json", "motion.json", "mp4", "mkv", "webm", "srt", "vtt"],
        default_window: (1220., 760.),
    },
    AppSpec {
        app: AppId::Plandra,
        id: "plandra",
        short_name: "Plandra",
        title: "Plandra CAD",
        subtitle: "Plantas 2D, interiores e blockout",
        accent: Accent::Cobalt,
        icon_slug: "ruler",
        extensions: &["plan.json", "dxf"],
        default_window: (1160., 740.),
    },
    AppSpec {
        app: AppId::Tablen,
        id: "tablen",
        short_name: "Tablen",
        title: "Tablen Codex",
        subtitle: "Planilhas, balanceamento e narrativa",
        accent: Accent::Nebula,
        icon_slug: "book-open",
        extensions: &["codex.json", "csv", "tsv", "xlsx"],
        default_window: (1140., 740.),
    },
    AppSpec {
        app: AppId::Ignera,
        id: "ignera",
        short_name: "Ignera",
        title: "Ignera Muse",
        subtitle: "IA generativa, moodboards e aprovações",
        accent: Accent::Aurora,
        icon_slug: "sparkles",
        extensions: &["muse.json", "approvals.json"],
        default_window: (1080., 720.),
    },
];

/// Return the static specification for an [`AppId`].
pub const fn spec(app: AppId) -> &'static AppSpec {
    &SPECS[app as usize]
}
