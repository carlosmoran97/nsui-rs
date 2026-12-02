use anyhow::{Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Retroarch,
    GbaVc,
    NesVc,
    GbVc,
    Snes9x,
    Virtuanes,
}

#[derive(Clone, Copy, Debug)]
pub struct Engine {
    pub id: &'static str,
    pub name: &'static str,
    pub asset: &'static str,
    pub layout: Layout,
    pub bios: Option<&'static str>,
}

const fn ra(
    id: &'static str,
    name: &'static str,
    asset: &'static str,
    bios: Option<&'static str>,
) -> Engine {
    Engine {
        id,
        name,
        asset,
        layout: Layout::Retroarch,
        bios,
    }
}
const GBA: &[Engine] = &[
    Engine {
        id: "vc",
        name: "GBA Virtual Console (AGB_FIRM)",
        asset: "gba_vc",
        layout: Layout::GbaVc,
        bios: None,
    },
    ra("mgba", "RetroArch mGBA", "gba_mgba", None),
    ra("gpsp", "RetroArch gpSP", "gba_gpsp", Some("gba_bios.bin")),
];
const NES: &[Engine] = &[
    Engine {
        id: "vc",
        name: "NES Virtual Console",
        asset: "nes_vc",
        layout: Layout::NesVc,
        bios: None,
    },
    ra("fceumm", "RetroArch FCEUmm", "nes_fceumm", None),
    ra("quicknes", "RetroArch QuickNES", "nes_quicknes", None),
    ra("nestopia", "RetroArch Nestopia", "nes_nestopia", None),
    Engine {
        id: "virtuanes",
        name: "VirtuaNES for 3DS",
        asset: "nes_virtuanes_for_3ds",
        layout: Layout::Virtuanes,
        bios: None,
    },
];
const FDS: &[Engine] = &[
    ra(
        "fceumm",
        "RetroArch FCEUmm",
        "nes_fceumm",
        Some("disksys.rom"),
    ),
    ra(
        "nestopia",
        "RetroArch Nestopia",
        "nes_nestopia",
        Some("disksys.rom"),
    ),
];
const GB: &[Engine] = &[
    ra("gambatte", "RetroArch Gambatte", "gb_gambatte", None),
    ra("tgb-dual", "RetroArch TGB Dual", "gb_tgb_dual", None),
    Engine {
        id: "vc",
        name: "Game Boy Virtual Console",
        asset: "gb_vc",
        layout: Layout::GbVc,
        bios: None,
    },
    Engine {
        id: "vc-link",
        name: "Virtual Console with linking",
        asset: "gbc_vc_linking",
        layout: Layout::GbVc,
        bios: None,
    },
    Engine {
        id: "vc-alt",
        name: "Virtual Console alternative",
        asset: "gb_vc_alternative",
        layout: Layout::GbVc,
        bios: None,
    },
];
const SNES: &[Engine] = &[
    Engine {
        id: "snes9x",
        name: "Snes9x for Old 3DS",
        asset: "snes_snes9x_for_old_3ds",
        layout: Layout::Snes9x,
        bios: None,
    },
    ra(
        "pocketsnes",
        "RetroArch PocketSNES",
        "snes_pocketsnes",
        None,
    ),
    ra("catsfc", "RetroArch CATSFC", "snes_catsfc", None),
    ra(
        "catsfc-plus",
        "RetroArch CATSFC Plus",
        "snes_catsfc_plus",
        None,
    ),
];
const GEN: &[Engine] = &[
    ra("picodrive", "RetroArch PicoDrive", "gen_picodrive", None),
    ra(
        "genesis-plus-gx",
        "RetroArch Genesis Plus GX",
        "gen_genesis_plus_gx",
        None,
    ),
];
const GG: &[Engine] = &[ra(
    "genesis-plus-gx",
    "RetroArch Genesis Plus GX",
    "gen_genesis_plus_gx",
    None,
)];
const PCE: &[Engine] = &[
    ra(
        "pce-fast",
        "RetroArch Mednafen PCE Fast",
        "pce_mednafen_pce_fast",
        None,
    ),
    ra(
        "supergrafx",
        "RetroArch Mednafen SuperGrafx",
        "pce_mednafen_supergrafx",
        None,
    ),
];
const LNX: &[Engine] = &[
    ra(
        "handy",
        "RetroArch Handy",
        "lnx_handy",
        Some("lynxboot.img"),
    ),
    ra(
        "mednafen-lynx",
        "RetroArch Mednafen Lynx",
        "lnx_mednafen_lynx",
        Some("lynxboot.img"),
    ),
];
const WS: &[Engine] = &[ra(
    "mednafen-ws",
    "RetroArch Mednafen WonderSwan",
    "ws_mednafen_wonderswan",
    None,
)];
const NGP: &[Engine] = &[ra(
    "neopop",
    "RetroArch Beetle NeoPop",
    "ngp_beetle_neopop",
    None,
)];
const A26: &[Engine] = &[ra("stella", "RetroArch Stella", "a26_stella", None)];
const A78: &[Engine] = &[ra(
    "prosystem",
    "RetroArch ProSystem",
    "a78_prosystem",
    None,
)];
const OD2: &[Engine] = &[ra("o2em", "RetroArch O2EM", "od2_o2em", Some("o2rom.bin"))];
const GW: &[Engine] = &[ra(
    "game-and-watch",
    "RetroArch Game & Watch",
    "gw_game_and_watch",
    None,
)];
const PSX: &[Engine] = &[ra(
    "pcsx-rearmed",
    "RetroArch PCSX ReARMed",
    "psx_pcsx_rearmed",
    Some("scph5501.bin"),
)];
const S32: &[Engine] = &[ra(
    "picodrive",
    "RetroArch PicoDrive",
    "gen_picodrive",
    None,
)];

#[derive(Clone, Copy, Debug)]
pub struct Platform {
    pub id: &'static str,
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub size: [u32; 2],
    pub engines: &'static [Engine],
}
pub const PLATFORMS: &[Platform] = &[
    Platform {
        id: "gba",
        name: "Game Boy Advance",
        extensions: &["gba", "agb"],
        size: [240, 160],
        engines: GBA,
    },
    Platform {
        id: "gb",
        name: "Game Boy",
        extensions: &["gb", "sgb"],
        size: [160, 144],
        engines: GB,
    },
    Platform {
        id: "gbc",
        name: "Game Boy Color",
        extensions: &["gbc", "cgb"],
        size: [160, 144],
        engines: GB,
    },
    Platform {
        id: "nes",
        name: "NES / Famicom",
        extensions: &["nes"],
        size: [256, 240],
        engines: NES,
    },
    Platform {
        id: "snes",
        name: "SNES / Super Famicom",
        extensions: &["sfc", "smc"],
        size: [256, 224],
        engines: SNES,
    },
    Platform {
        id: "fds",
        name: "Famicom Disk System",
        extensions: &["fds"],
        size: [256, 240],
        engines: FDS,
    },
    Platform {
        id: "gen",
        name: "Genesis / Mega Drive",
        extensions: &["md", "gen", "smd"],
        size: [320, 224],
        engines: GEN,
    },
    Platform {
        id: "sms",
        name: "Master System",
        extensions: &["sms"],
        size: [256, 192],
        engines: GEN,
    },
    Platform {
        id: "gg",
        name: "Game Gear",
        extensions: &["gg"],
        size: [160, 144],
        engines: GG,
    },
    Platform {
        id: "sg",
        name: "SG-1000",
        extensions: &["sg", "sg1"],
        size: [256, 192],
        engines: GG,
    },
    Platform {
        id: "s32",
        name: "Sega 32X",
        extensions: &["32x"],
        size: [320, 224],
        engines: S32,
    },
    Platform {
        id: "pce",
        name: "TurboGrafx-16 / PC Engine",
        extensions: &["pce", "sgx"],
        size: [256, 240],
        engines: PCE,
    },
    Platform {
        id: "a26",
        name: "Atari 2600",
        extensions: &["a26"],
        size: [160, 192],
        engines: A26,
    },
    Platform {
        id: "a78",
        name: "Atari 7800",
        extensions: &["a78"],
        size: [320, 240],
        engines: A78,
    },
    Platform {
        id: "lnx",
        name: "Atari Lynx",
        extensions: &["lnx", "lyx"],
        size: [160, 102],
        engines: LNX,
    },
    Platform {
        id: "ngp",
        name: "Neo Geo Pocket",
        extensions: &["ngp"],
        size: [160, 152],
        engines: NGP,
    },
    Platform {
        id: "ngc",
        name: "Neo Geo Pocket Color",
        extensions: &["ngc", "ngpc"],
        size: [160, 152],
        engines: NGP,
    },
    Platform {
        id: "ws",
        name: "WonderSwan",
        extensions: &["ws"],
        size: [224, 144],
        engines: WS,
    },
    Platform {
        id: "wsc",
        name: "WonderSwan Color",
        extensions: &["wsc"],
        size: [224, 144],
        engines: WS,
    },
    Platform {
        id: "od2",
        name: "Odyssey² / Videopac",
        extensions: &["o2"],
        size: [320, 240],
        engines: OD2,
    },
    Platform {
        id: "gw",
        name: "Game & Watch",
        extensions: &["mgw"],
        size: [320, 240],
        engines: GW,
    },
    Platform {
        id: "psx",
        name: "PlayStation",
        extensions: &["pbp", "cue", "img", "iso"],
        size: [320, 240],
        engines: PSX,
    },
];
pub fn platform(id: &str) -> Result<&'static Platform> {
    PLATFORMS
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| anyhow::anyhow!("Unknown platform: {id}"))
}
impl Platform {
    pub fn engine(&self, id: &str) -> Result<Engine> {
        if let Some(e) = self.engines.iter().find(|e| e.id == id) {
            return Ok(*e);
        }
        bail!("Engine {id} is unavailable for {}", self.name)
    }
}
