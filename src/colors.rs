//! File categories and the color palette of the cell view.

use eframe::egui::Color32;

pub struct Category {
    pub name: &'static str,
    pub color: Color32,
    exts: &'static [&'static str],
}

pub const CATEGORIES: &[Category] = &[
    Category {
        name: "Other",
        color: Color32::from_rgb(140, 146, 158),
        exts: &[],
    },
    Category {
        name: "Video",
        color: Color32::from_rgb(222, 86, 86),
        exts: &[
            "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg", "ts", "m2ts", "vob", "3gp",
        ],
    },
    Category {
        name: "Audio",
        color: Color32::from_rgb(232, 150, 60),
        exts: &["mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "aiff", "mid"],
    },
    Category {
        name: "Image",
        color: Color32::from_rgb(226, 200, 70),
        exts: &[
            "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "raw", "cr2", "nef", "arw", "dng",
            "psd", "svg", "ico", "tga", "exr", "hdr", "dds",
        ],
    },
    Category {
        name: "Archive",
        color: Color32::from_rgb(170, 110, 220),
        exts: &[
            "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "cab", "tgz", "lz4", "pak", "nupkg", "jar",
        ],
    },
    Category {
        name: "Disk image",
        color: Color32::from_rgb(214, 102, 170),
        exts: &["iso", "img", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "wim", "esd", "dmg"],
    },
    Category {
        name: "Program",
        color: Color32::from_rgb(80, 150, 230),
        exts: &[
            "exe", "dll", "sys", "msi", "msp", "so", "lib", "a", "o", "obj", "pdb", "bin", "dat", "ocx", "drv",
            "efi", "appx", "msix",
        ],
    },
    Category {
        name: "Document",
        color: Color32::from_rgb(90, 190, 120),
        exts: &[
            "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "txt", "rtf", "md", "csv",
            "epub", "msg", "pst", "ost", "one",
        ],
    },
    Category {
        name: "Code",
        color: Color32::from_rgb(70, 196, 196),
        exts: &[
            "rs", "c", "cpp", "h", "hpp", "cs", "java", "py", "js", "ts", "tsx", "jsx", "go", "html", "css", "json",
            "xml", "yaml", "yml", "toml", "sh", "ps1", "bat", "cmd", "sql", "lua", "php", "rb", "kt", "swift",
        ],
    },
    Category {
        name: "Database / Cache",
        color: Color32::from_rgb(150, 120, 90),
        exts: &["db", "sqlite", "mdb", "accdb", "ldf", "mdf", "log", "tmp", "cache", "etl", "evtx", "dmp"],
    },
];

pub fn category_of(file_name: &str) -> u8 {
    let Some(dot) = file_name.rfind('.') else {
        return 0;
    };
    let ext = &file_name[dot + 1..];
    if ext.is_empty() || ext.len() > 8 {
        return 0;
    }
    let mut buf = [0u8; 8];
    for (i, b) in ext.bytes().enumerate() {
        buf[i] = b.to_ascii_lowercase();
    }
    let ext = &buf[..ext.len()];
    for (i, c) in CATEGORIES.iter().enumerate().skip(1) {
        if c.exts.iter().any(|e| e.as_bytes() == ext) {
            return i as u8;
        }
    }
    0
}

#[inline]
pub fn file_color(category: u8) -> Color32 {
    CATEGORIES
        .get(category as usize)
        .map(|c| c.color)
        .unwrap_or(CATEGORIES[0].color)
}

/// Frame color of a directory at a given nesting depth.
pub fn dir_frame_color(depth: usize) -> Color32 {
    const SHADES: [Color32; 4] = [
        Color32::from_rgb(58, 64, 78),
        Color32::from_rgb(70, 76, 92),
        Color32::from_rgb(64, 70, 86),
        Color32::from_rgb(76, 82, 98),
    ];
    SHADES[depth % SHADES.len()]
}

/// Color used for a directory that is too small to show its contents.
pub fn dir_solid_color() -> Color32 {
    Color32::from_rgb(110, 118, 136)
}

#[inline]
pub fn scale(c: Color32, f: f32) -> Color32 {
    let s = |v: u8| ((v as f32) * f).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(s(c.r()), s(c.g()), s(c.b()))
}

#[inline]
pub fn text_color_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 140.0 {
        Color32::from_rgb(20, 20, 24)
    } else {
        Color32::from_rgb(245, 245, 250)
    }
}
