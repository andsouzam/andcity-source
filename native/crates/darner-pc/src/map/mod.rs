//! Interactive Leonida Map (`F1 > Map` and Pause Menu > `Leonida Map`).
//!
//! Uses stitched day/night raster tiles and merged PT-BR/EN location metadata exported from our
//! `vice-mapa` data set (`CC BY 4.0`). Supports live player GPS (`trainer`), search, category
//! filters, pan/zoom/click selection, safe ground-probing teleportation, and deep-linking to the
//! live web atlas.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use darner_core::i18n;

pub(crate) mod page;

const DAY_JPG: &[u8] = include_bytes!("map_day.jpg");
const NIGHT_JPG: &[u8] = include_bytes!("map_night.jpg");
const POIS_ZLIB: &[u8] = include_bytes!("map_pois.tsv.z");

pub(crate) const WEB_BASE_URL: &str = "https://andsouzam.github.io/vice-mapa/";

/// Tile coverage in map units (`coords.ts`: `160..832 x 160..800`), stitched at `4 px / unit` (`2688 x 2560`).
const TILE_MIN_X: f32 = 160.0;
const TILE_MAX_X: f32 = 832.0;
const TILE_MIN_Y: f32 = 160.0;
const TILE_MAX_Y: f32 = 800.0;
const IMG_SCALE: f32 = 4.0;
const TILE_IMG_PX: f32 = 1024.0;

const DEFAULT_CENTER: [f32; 2] = [496.0, 480.0];
const DEFAULT_ZOOM: f32 = 1.0;
const MIN_ZOOM: f32 = 0.55;
const MAX_ZOOM: f32 = 36.0;
const ZOOM_STEPS: [f32; 8] = [0.7, 1.0, 1.6, 2.8, 5.0, 9.0, 16.0, 28.0];

const POI_LIST_CAP: usize = 160;
const GRID_DIM: usize = 64;
const GRID_CELL_UNITS: f32 = 1024.0 / GRID_DIM as f32;
const CLUSTER_BELOW_ZOOM: f32 = 4.2;

/// Major and secondary Leonida region names (`vice-mapa/public/data/labels.json`), `(label, map_x, map_y, major)`.
pub(crate) const REGION_LABELS: &[(&str, f32, f32, bool)] = &[
    ("VICE CITY", 503.9, 489.7, true),
    ("VICE BEACH", 558.6, 485.3, false),
    ("PORT GELLHORN", 305.8, 379.8, true),
    ("AMBROSIA", 415.8, 380.8, true),
    ("LAKE LEONIDA", 418.0, 446.0, false),
    ("WANING SANDS", 503.1, 387.4, false),
    ("GLORIANA KEY", 533.3, 557.0, false),
    ("HAMLET", 421.4, 610.6, true),
    ("CAPRI", 289.3, 506.8, false),
    ("WATSON BAY", 358.9, 619.5, false),
    ("KEY LENTO", 437.0, 700.4, true),
];
const DECOMPRESS_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct KindMeta {
    pub key: String,
    pub group_pt: String,
    pub group_en: String,
    pub name_pt: String,
    pub name_en: String,
    pub rgb: [u8; 3],
    pub pinnable: bool,
    pub completion: bool,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Poi {
    pub id: String,
    pub kind_idx: u16,
    pub x: f32,
    pub y: f32,
    pub name_pt: String,
    pub name_en: String,
    pub type_pt: String,
    pub type_en: String,
    pub area: String,
    pub desc_pt: String,
    pub desc_en: String,
}

pub(crate) struct Catalog {
    pub kinds: Vec<KindMeta>,
    pub kind_order: Vec<usize>,
    pub pois: Vec<Poi>,
    pub grid: Vec<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClusterBubble {
    pub mx: f32,
    pub my: f32,
    pub sx: f32,
    pub sy: f32,
    pub r_px: f32,
    pub count: usize,
    pub rgb: [u8; 3],
    pub min_m: [f32; 2],
    pub max_m: [f32; 2],
}

struct BaseImage {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

#[derive(Clone, Debug)]
struct ViewMetrics {
    /// Bounding rectangle in canvas coordinates `[x0, y0, x1, y1]`.
    canvas_rect: [i32; 4],
    /// Top-left corner of the painted menu box inside the full output image.
    output_at: (u32, u32),
    /// Menu UI scale factor.
    k: f32,
    center: [f32; 2],
    px_per_unit: f32,
    /// POI index + canvas coordinates `[cx, cy]` for crisp hit testing.
    drawn_pins: Vec<(usize, f32, f32)>,
    /// Clustered POI bubbles rendered when zoomed out.
    drawn_clusters: Vec<ClusterBubble>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MapCanvasData {
    pub center: [f32; 2],
    pub zoom: f32,
    pub night: bool,
    pub fullscreen: bool,
    pub follow_player: bool,
    pub kind_filter: Option<usize>,
    pub search: String,
    pub filtered: Arc<Vec<usize>>,
    pub selected_poi: Option<usize>,
    pub custom_pin: Option<[f32; 2]>,
    pub player: Option<[f32; 4]>,
    pub waypoint: Option<[f32; 2]>,
    pub pt: bool,
    pub has_hovered_target: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Row {
    FocusPlayer,
    Style,
    Category,
    Search,
    Zoom,
    Fullscreen,
    Teleport,
    OpenWeb,
    Poi(usize),
}

struct State {
    center: [f32; 2],
    zoom: f32,
    night: bool,
    fullscreen: bool,
    follow_player: bool,
    /// Index in `Catalog.kind_order` + 1 (`0` = all categories).
    category_pick: usize,
    search: String,
    filtered: Arc<Vec<usize>>,
    selected_poi: Option<usize>,
    custom_pin: Option<[f32; 2]>,
    drag_last_out: Option<(i32, i32)>,
}

impl Default for State {
    fn default() -> Self {
        let mut s = Self {
            center: DEFAULT_CENTER,
            zoom: DEFAULT_ZOOM,
            night: false,
            fullscreen: false,
            follow_player: true,
            category_pick: 0,
            search: String::new(),
            filtered: Arc::new(Vec::new()),
            selected_poi: None,
            custom_pin: None,
            drag_last_out: None,
        };
        rebuild_filter(&mut s);
        s
    }
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();
static DAY_IMAGE: OnceLock<Option<BaseImage>> = OnceLock::new();
static NIGHT_IMAGE: OnceLock<Option<BaseImage>> = OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);
static LAST_METRICS: Mutex<Option<ViewMetrics>> = Mutex::new(None);

fn state_guard() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = state_guard();
    let st = guard.get_or_insert_with(State::default);
    f(st)
}

fn is_portuguese() -> bool {
    i18n::language().starts_with("pt")
}

fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(parse_catalog)
}

fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return [120, 215, 255];
    }
    let byte = |i| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(180);
    [byte(0), byte(2), byte(4)]
}

fn parse_catalog() -> Catalog {
    let mut groups_pt = std::collections::HashMap::<String, String>::new();
    let mut kinds = Vec::<KindMeta>::new();
    let mut kind_map = std::collections::HashMap::<String, u16>::new();
    let mut pois = Vec::<Poi>::new();

    let mut out = vec![0u8; DECOMPRESS_LIMIT];
    let text = match darner_deflate::Decompressor::new().and_then(|mut d| d.zlib(POIS_ZLIB, &mut out).ok()) {
        Some(len) => String::from_utf8_lossy(&out[..len]).into_owned(),
        None => {
            tracing::warn!("map: could not decompress POI database");
            String::new()
        }
    };

    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        match cols.first().copied() {
            Some("G") if cols.len() >= 3 => {
                groups_pt.insert(cols[1].to_owned(), cols[2].to_owned());
            }
            Some("K") if cols.len() >= 8 => {
                let idx = kinds.len() as u16;
                let group_en = cols[2].to_owned();
                let group_pt = groups_pt.get(&group_en).cloned().unwrap_or_else(|| group_en.clone());
                kind_map.insert(cols[1].to_owned(), idx);
                kinds.push(KindMeta {
                    key: cols[1].to_owned(),
                    group_pt,
                    group_en,
                    name_pt: cols[3].to_owned(),
                    name_en: cols[4].to_owned(),
                    rgb: parse_hex_rgb(cols[5]),
                    pinnable: cols[6] == "1",
                    completion: cols[7] == "1",
                    count: 0,
                });
            }
            Some("P") if cols.len() >= 12 => {
                let kind_idx = kind_map.get(cols[2]).copied().unwrap_or(0);
                let x = cols[3].parse::<f32>().unwrap_or(512.0);
                let y = cols[4].parse::<f32>().unwrap_or(512.0);
                let name_en = cols[6].to_owned();
                let name_pt = if cols[5] == "=" { name_en.clone() } else { cols[5].to_owned() };
                let desc_en = cols[11].to_owned();
                let desc_pt = if cols[10] == "=" { desc_en.clone() } else { cols[10].to_owned() };
                if let Some(k) = kinds.get_mut(usize::from(kind_idx)) {
                    k.count += 1;
                }
                pois.push(Poi {
                    id: cols[1].to_owned(),
                    kind_idx,
                    x,
                    y,
                    name_pt,
                    name_en,
                    type_pt: cols[7].to_owned(),
                    type_en: cols[8].to_owned(),
                    area: cols[9].to_owned(),
                    desc_pt,
                    desc_en,
                });
            }
            _ => {}
        }
    }

    let mut kind_order: Vec<usize> = (0..kinds.len()).filter(|&i| kinds[i].count > 0).collect();
    kind_order.sort_by(|&a, &b| kinds[a].name_pt.to_lowercase().cmp(&kinds[b].name_pt.to_lowercase()));
    let mut grid = vec![Vec::new(); GRID_DIM * GRID_DIM];
    for (idx, p) in pois.iter().enumerate() {
        let gx = (p.x / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
        let gy = (p.y / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
        grid[gy * GRID_DIM + gx].push(idx);
    }
    Catalog { kinds, kind_order, pois, grid }
}

fn base_image(night: bool) -> Option<&'static BaseImage> {
    let slot = if night { &NIGHT_IMAGE } else { &DAY_IMAGE };
    let bytes = if night { NIGHT_JPG } else { DAY_JPG };
    slot.get_or_init(|| match decode_jpeg_bgra(bytes) {
        Ok(img) => Some(img),
        Err(err) => {
            tracing::warn!(night, "map: failed to decode base map JPEG: {err}");
            None
        }
    })
    .as_ref()
}

// --- Multi-Zoom High-Resolution Tile Pack (`leonida_map.pak`, z=1..4 up to 64 px/unit) -------------------------

#[derive(Clone, Copy, Debug)]
struct PakEntry {
    style: u8,
    z: u8,
    tx: u16,
    ty: u16,
    flags: u16,
    solid_or_offset: u64,
    len: u32,
}

#[derive(Clone)]
enum CachedTile {
    Bitmap(Arc<BaseImage>),
    Flat([u8; 3]), // BGR
}

struct TilePack {
    file: File,
    entries: Vec<PakEntry>,
    lru: Vec<((u8, u8, u16, u16), CachedTile)>,
}

impl TilePack {
    const LRU_CAP: usize = 48;

    fn candidates() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        // 1. Directory containing `darner_native.dll`
        unsafe {
            use windows_sys::Win32::Foundation::HMODULE;
            use windows_sys::Win32::System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                GetModuleFileNameW, GetModuleHandleExW,
            };
            let mut hmod: HMODULE = std::ptr::null_mut();
            let addr = Self::open as *const () as *const u16;
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                addr,
                &mut hmod,
            ) != 0
            {
                let mut buf = [0u16; 1024];
                let n = GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as u32) as usize;
                if n > 0 && n < buf.len() {
                    if let Some(p) = PathBuf::from(String::from_utf16_lossy(&buf[..n])).parent() {
                        dirs.push(p.join("leonida_map.pak"));
                    }
                }
            }
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            dirs.push(dir.join("native").join("leonida_map.pak"));
            dirs.push(dir.join("leonida_map.pak"));
        }
        dirs
    }

    fn open() -> Option<Self> {
        for path in Self::candidates() {
            let Ok(mut f) = File::open(&path) else { continue };
            let mut hdr = [0u8; 12];
            if f.read_exact(&mut hdr).is_err() || &hdr[..8] != b"LDMP0001" {
                continue;
            }
            let count = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
            if count == 0 || count > 200_000 {
                continue;
            }
            let mut raw = vec![0u8; count * 20];
            if f.read_exact(&mut raw).is_err() {
                continue;
            }
            let mut entries = Vec::with_capacity(count);
            for chunk in raw.chunks_exact(20) {
                entries.push(PakEntry {
                    style: chunk[0],
                    z: chunk[1],
                    tx: u16::from_le_bytes([chunk[2], chunk[3]]),
                    ty: u16::from_le_bytes([chunk[4], chunk[5]]),
                    flags: u16::from_le_bytes([chunk[6], chunk[7]]),
                    solid_or_offset: u64::from_le_bytes([
                        chunk[8], chunk[9], chunk[10], chunk[11], chunk[12], chunk[13], chunk[14], chunk[15],
                    ]),
                    len: u32::from_le_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]),
                });
            }
            tracing::info!(path = %path.display(), tiles = count, "map: loaded high-res leonida_map.pak");
            return Some(Self { file: f, entries, lru: Vec::with_capacity(Self::LRU_CAP) });
        }
        None
    }

    fn find(&self, style: u8, z: u8, tx: u16, ty: u16) -> Option<PakEntry> {
        let key = (style, z, ty, tx);
        let idx = self
            .entries
            .binary_search_by_key(&key, |e| (e.style, e.z, e.ty, e.tx))
            .ok()?;
        Some(self.entries[idx])
    }

    fn get_tile(&mut self, style: u8, z: u8, tx: i32, ty: i32) -> Option<CachedTile> {
        if tx < 0 || ty < 0 || tx > u16::MAX as i32 || ty > u16::MAX as i32 {
            return None;
        }
        let key = (style, z, tx as u16, ty as u16);
        if let Some(pos) = self.lru.iter().position(|(k, _)| *k == key) {
            let entry = self.lru.remove(pos);
            let tile = entry.1.clone();
            self.lru.push(entry);
            return Some(tile);
        }
        let meta = self.find(style, z, tx as u16, ty as u16)?;
        let tile = if meta.flags == 1 {
            let r = (meta.solid_or_offset & 0xFF) as u8;
            let g = ((meta.solid_or_offset >> 8) & 0xFF) as u8;
            let b = ((meta.solid_or_offset >> 16) & 0xFF) as u8;
            CachedTile::Flat([b, g, r])
        } else {
            let mut jpg = vec![0u8; meta.len as usize];
            self.file.seek(SeekFrom::Start(meta.solid_or_offset)).ok()?;
            self.file.read_exact(&mut jpg).ok()?;
            let img = decode_jpeg_bgra(&jpg).ok()?;
            CachedTile::Bitmap(Arc::new(img))
        };
        if self.lru.len() >= Self::LRU_CAP {
            self.lru.remove(0);
        }
        self.lru.push((key, tile.clone()));
        Some(tile)
    }
}

static TILE_PACK: OnceLock<Option<Mutex<TilePack>>> = OnceLock::new();

fn tile_pack() -> Option<&'static Mutex<TilePack>> {
    TILE_PACK.get_or_init(|| TilePack::open().map(Mutex::new)).as_ref()
}

fn decode_jpeg_bgra(bytes: &[u8]) -> windows::core::Result<BaseImage> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory, IWICPalette,
        WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::Interface;
    // SAFETY: local COM decoding of static memory slice; decoder objects stay on this thread and release before return.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0u32, 0u32);
        frame.GetSize(&mut width, &mut height)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let source: IWICBitmapSource = converter.cast()?;
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        source.CopyPixels(std::ptr::null(), width * 4, &mut bgra)?;
        Ok(BaseImage { width, height, bgra })
    }
}

pub(crate) fn game_to_map(gx: f32, gy: f32) -> [f32; 2] {
    [(gx + 16_384.0) / 32.0, (16_384.0 - gy) / 32.0]
}

pub(crate) fn map_to_game(mx: f32, my: f32) -> [f32; 2] {
    [mx * 32.0 - 16_384.0, 16_384.0 - my * 32.0]
}

fn clamp_center(c: [f32; 2]) -> [f32; 2] {
    [c[0].clamp(80.0, 944.0), c[1].clamp(80.0, 944.0)]
}

fn selected_kind_index(st: &State, cat: &Catalog) -> Option<usize> {
    st.category_pick.checked_sub(1).and_then(|i| cat.kind_order.get(i).copied())
}

fn rebuild_filter(st: &mut State) {
    let cat = catalog();
    let kind_filter = selected_kind_index(st, cat);
    let q = st.search.trim().to_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    let mut matches: Vec<usize> = cat
        .pois
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            if let Some(k) = kind_filter
                && usize::from(p.kind_idx) != k
            {
                return false;
            }
            if terms.is_empty() {
                return true;
            }
            let hay_pt = format!(
                "{} {} {} {} {} {}",
                p.name_pt, p.name_en, p.type_pt, p.type_en, p.area, p.desc_pt
            )
            .to_lowercase();
            terms.iter().all(|t| hay_pt.contains(t))
        })
        .map(|(i, _)| i)
        .collect();

    // Prioritize pinnable items first and sort closer items first when narrowed.
    if !terms.is_empty() || kind_filter.is_some() {
        let [cx, cy] = st.center;
        matches.sort_by(|&a, &b| {
            let pa = &cat.pois[a];
            let pb = &cat.pois[b];
            let da = (pa.x - cx).powi(2) + (pa.y - cy).powi(2);
            let db = (pb.x - cx).powi(2) + (pb.y - cy).powi(2);
            da.total_cmp(&db)
        });
    } else {
        matches.sort_by(|&a, &b| {
            let ka = &cat.kinds[usize::from(cat.pois[a].kind_idx)];
            let kb = &cat.kinds[usize::from(cat.pois[b].kind_idx)];
            (kb.completion as u8).cmp(&(ka.completion as u8)).then_with(|| a.cmp(&b))
        });
    }
    st.filtered = Arc::new(matches);
}

pub(crate) fn rows() -> Vec<Row> {
    with_state(|st| {
        let mut out = vec![
            Row::FocusPlayer,
            Row::Style,
            Row::Category,
            Row::Search,
            Row::Zoom,
            Row::Fullscreen,
            Row::Teleport,
            Row::OpenWeb,
        ];
        let cap = if st.fullscreen { 0 } else { POI_LIST_CAP.min(st.filtered.len()) };
        for &poi_idx in &st.filtered[..cap] {
            out.push(Row::Poi(poi_idx));
        }
        out
    })
}

pub(crate) fn is_fullscreen() -> bool {
    with_state(|st| st.fullscreen)
}

pub(crate) fn set_fullscreen(on: bool) {
    with_state(|st| st.fullscreen = on);
}

pub(crate) fn snapshot() -> MapCanvasData {
    let tel = crate::trainer::map_telemetry();
    let pt = is_portuguese();
    with_state(|st| {
        if st.follow_player
            && let Some(t) = tel
        {
            st.center = clamp_center(game_to_map(t.player[0], t.player[1]));
        }
        let cat = catalog();
        let has_hovered_target = st.selected_poi.is_some()
            || st.custom_pin.is_some()
            || tel.and_then(|t| t.waypoint).is_some();
        MapCanvasData {
            center: st.center,
            zoom: st.zoom,
            night: st.night,
            fullscreen: st.fullscreen,
            follow_player: st.follow_player,
            kind_filter: selected_kind_index(st, cat),
            search: st.search.clone(),
            filtered: st.filtered.clone(),
            selected_poi: st.selected_poi,
            custom_pin: st.custom_pin,
            player: tel.map(|t| t.player),
            waypoint: tel.and_then(|t| t.waypoint).map(|w| game_to_map(w[0], w[1])),
            pt,
            has_hovered_target,
        }
    })
}

pub(crate) fn section_title() -> &'static str {
    "map.section"
}

pub(crate) fn label(row: Row) -> String {
    let pt = is_portuguese();
    let cat = catalog();
    match row {
        Row::FocusPlayer => i18n::text("map.row.gps").to_owned(),
        Row::Style => i18n::text("map.row.style").to_owned(),
        Row::Category => i18n::text("map.row.category").to_owned(),
        Row::Search => i18n::text("map.row.search").to_owned(),
        Row::Zoom => i18n::text("map.row.zoom").to_owned(),
        Row::Fullscreen => i18n::text("map.row.fullscreen").to_owned(),
        Row::Teleport => i18n::text("map.row.teleport").to_owned(),
        Row::OpenWeb => i18n::text("map.row.open_web").to_owned(),
        Row::Poi(idx) => cat
            .pois
            .get(idx)
            .map(|p| if pt { p.name_pt.clone() } else { p.name_en.clone() })
            .unwrap_or_default(),
    }
}

pub(crate) fn value(row: Row) -> String {
    let pt = is_portuguese();
    let cat = catalog();
    let tel = crate::trainer::map_telemetry();
    with_state(|st| match row {
        Row::FocusPlayer => {
            if st.follow_player {
                i18n::text("map.value.gps_follow").to_owned()
            } else {
                i18n::text("map.value.gps_free").to_owned()
            }
        }
        Row::Style => i18n::text(if st.night { "map.style.night" } else { "map.style.day" }).to_owned(),
        Row::Category => match selected_kind_index(st, cat) {
            None => format!("{} ({})", i18n::text("map.category.all"), cat.pois.len()),
            Some(ki) => {
                let k = &cat.kinds[ki];
                let name = if pt { &k.name_pt } else { &k.name_en };
                format!("{name} ({})", k.count)
            }
        },
        Row::Search => {
            if st.search.is_empty() {
                format!("{} ({})", i18n::text("map.search.none"), st.filtered.len())
            } else {
                format!("\"{}\" ({})", st.search, st.filtered.len())
            }
        }
        Row::Zoom => format!("{:.1}x", st.zoom),
        Row::Fullscreen => i18n::text("map.mode.fullscreen").to_owned(),
        Row::Teleport => target_name(st, cat, tel, pt).unwrap_or_else(|| i18n::text("map.teleport.pick").to_owned()),
        Row::OpenWeb => "andsouzam.github.io".to_owned(),
        Row::Poi(idx) => {
            let Some(p) = cat.pois.get(idx) else { return String::new() };
            if let Some(t) = tel {
                let [px, py] = game_to_map(t.player[0], t.player[1]);
                let meters = ((p.x - px).hypot(p.y - py) * 32.0).round() as i32;
                format!("{meters} m")
            } else if pt {
                p.type_pt.clone()
            } else {
                p.type_en.clone()
            }
        }
    })
}

pub(crate) fn choices(row: Row) -> Vec<String> {
    let pt = is_portuguese();
    let cat = catalog();
    match row {
        Row::FocusPlayer => vec![i18n::text("map.value.gps_free").to_owned(), i18n::text("map.value.gps_follow").to_owned()],
        Row::Style => vec![i18n::text("map.style.day").to_owned(), i18n::text("map.style.night").to_owned()],
        Row::Category => {
            let mut out = vec![format!("{} ({})", i18n::text("map.category.all"), cat.pois.len())];
            for &ki in &cat.kind_order {
                let k = &cat.kinds[ki];
                let name = if pt { &k.name_pt } else { &k.name_en };
                out.push(format!("{name} ({})", k.count));
            }
            out
        }
        Row::Zoom => ZOOM_STEPS.iter().map(|z| format!("{z:.1}x")).collect(),
        Row::Fullscreen => vec![i18n::text("map.mode.side").to_owned(), i18n::text("map.mode.fullscreen").to_owned()],
        _ => Vec::new(),
    }
}

pub(crate) fn choice_index(row: Row) -> Option<usize> {
    with_state(|st| match row {
        Row::FocusPlayer => Some(usize::from(st.follow_player)),
        Row::Style => Some(usize::from(st.night)),
        Row::Category => Some(st.category_pick),
        Row::Zoom => ZOOM_STEPS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (st.zoom - *a).abs().total_cmp(&(st.zoom - *b).abs()))
            .map(|(i, _)| i),
        Row::Fullscreen => Some(usize::from(st.fullscreen)),
        _ => None,
    })
}

pub(crate) fn set_choice(row: Row, idx: usize) {
    with_state(|st| match row {
        Row::FocusPlayer => {
            st.follow_player = idx != 0;
            if st.follow_player
                && let Some(t) = crate::trainer::map_telemetry()
            {
                st.center = clamp_center(game_to_map(t.player[0], t.player[1]));
            }
        }
        Row::Style => st.night = idx != 0,
        Row::Category => {
            let total = catalog().kind_order.len() + 1;
            st.category_pick = idx % total;
            rebuild_filter(st);
            if let Some(&first) = st.filtered.first()
                && !st.follow_player
            {
                st.selected_poi = Some(first);
                st.custom_pin = None;
            }
        }
        Row::Zoom => {
            if let Some(&z) = ZOOM_STEPS.get(idx) {
                st.zoom = z;
            }
        }
        Row::Fullscreen => st.fullscreen = idx != 0,
        _ => {}
    });
}

pub(crate) fn switch(row: Row) -> Option<bool> {
    with_state(|st| match row {
        Row::FocusPlayer => Some(st.follow_player),
        Row::Fullscreen => Some(st.fullscreen),
        _ => None,
    })
}

pub(crate) fn is_action(row: Row) -> bool {
    matches!(row, Row::Search | Row::Fullscreen | Row::Teleport | Row::OpenWeb)
}

pub(crate) fn selected_about() -> (String, String, Vec<String>) {
    let pt = is_portuguese();
    let cat = catalog();
    let tel = crate::trainer::map_telemetry();
    with_state(|st| {
        if let Some(poi_idx) = st.selected_poi
            && let Some(p) = cat.pois.get(poi_idx)
        {
            let k = &cat.kinds[usize::from(p.kind_idx)];
            let title = if pt { &p.name_pt } else { &p.name_en };
            let kind_name = if pt { &k.name_pt } else { &k.name_en };
            let [gx, gy] = map_to_game(p.x, p.y);
            let mut body_parts = Vec::new();
            let desc = if pt { &p.desc_pt } else { &p.desc_en };
            if !desc.is_empty() {
                body_parts.push(desc.clone());
            }
            if !p.area.is_empty() {
                body_parts.push(format!("{}: {}", i18n::text("map.about.area"), p.area));
            }
            let body = if body_parts.is_empty() {
                format!("{kind_name}  •  X {:.0}, Y {:.0}", gx, gy)
            } else {
                body_parts.join("\n\n")
            };
            let mut notes = Vec::new();
            let mut meta = format!("{kind_name}\tX {:.0}, Y {:.0}", gx, gy);
            if let Some(t) = tel {
                let [px, py] = game_to_map(t.player[0], t.player[1]);
                let meters = ((p.x - px).hypot(p.y - py) * 32.0).round() as i32;
                meta.push_str(&format!("  •  {meters} m"));
            }
            notes.push(meta);
            return (title.clone(), body, notes);
        }
        if let Some([mx, my]) = st.custom_pin {
            let [gx, gy] = map_to_game(mx, my);
            let title = i18n::text("map.pin.custom").to_owned();
            let mut notes = vec![format!("X {:.0}, Y {:.0}", gx, gy)];
            if let Some(t) = tel {
                let [px, py] = game_to_map(t.player[0], t.player[1]);
                let meters = ((mx - px).hypot(my - py) * 32.0).round() as i32;
                notes.push(format!("{}\t{meters} m", i18n::text("map.about.distance")));
            }
            return (title, i18n::text("map.pin.help").to_owned(), notes);
        }
        let title = i18n::text("map.about.title").to_owned();
        let body = i18n::text("map.about.body").to_owned();
        let mut notes = Vec::new();
        if let Some(t) = tel {
            notes.push(format!("{}\tX {:.0}, Y {:.0}", i18n::text("map.about.player"), t.player[0], t.player[1]));
        }
        notes.push(format!("{}\t{}", i18n::text("map.about.count"), st.filtered.len()));
        (title, body, notes)
    })
}

pub(crate) fn about_row(row: Row) -> (String, String, Vec<String>) {
    if matches!(row, Row::Poi(_) | Row::Teleport | Row::FocusPlayer) {
        selected_about()
    } else {
        let key = match row {
            Row::Style => "map.about.style",
            Row::Category => "map.about.category",
            Row::Search => "map.about.search",
            Row::Zoom => "map.about.zoom",
            Row::Fullscreen => "map.about.fullscreen",
            Row::OpenWeb => "map.about.web",
            Row::FocusPlayer | Row::Teleport | Row::Poi(_) => unreachable!(),
        };
        let (title, body, mut notes) = selected_about();
        let hint = i18n::text(key).to_owned();
        notes.insert(0, hint);
        (title, body, notes)
    }
}

pub(crate) fn current_search() -> String {
    with_state(|st| st.search.clone())
}

pub(crate) fn apply_search(query: &str) {
    let trimmed = query.trim().to_owned();
    with_state(|st| {
        st.search = trimmed;
        rebuild_filter(st);
        if let Some(&first) = st.filtered.first() {
            let cat = catalog();
            let p = &cat.pois[first];
            st.selected_poi = Some(first);
            st.custom_pin = None;
            st.follow_player = false;
            st.center = clamp_center([p.x, p.y]);
            st.zoom = st.zoom.max(2.0);
        }
    });
}

pub(crate) enum Outcome {
    Quiet,
    Note(String),
    OpenSearch,
}

pub(crate) fn preview_row(row: Row) {
    if let Row::Poi(idx) = row {
        with_state(|st| {
            if let Some(p) = catalog().pois.get(idx) {
                st.selected_poi = Some(idx);
                st.custom_pin = None;
                st.follow_player = false;
                st.center = clamp_center([p.x, p.y]);
                if st.zoom < 1.6 {
                    st.zoom = 2.0;
                }
            }
        });
    }
}

pub(crate) fn run(row: Row, step: i32, reset: bool) -> Outcome {
    if reset {
        match row {
            Row::Search => {
                apply_search("");
                return Outcome::Quiet;
            }
            Row::Category => {
                set_choice(Row::Category, 0);
                return Outcome::Quiet;
            }
            Row::Zoom => {
                with_state(|st| st.zoom = DEFAULT_ZOOM);
                return Outcome::Quiet;
            }
            Row::FocusPlayer => {
                with_state(|st| {
                    st.follow_player = true;
                    st.selected_poi = None;
                    st.custom_pin = None;
                });
                return Outcome::Quiet;
            }
            _ => return Outcome::Quiet,
        }
    }

    match row {
        Row::FocusPlayer => {
            with_state(|st| {
                st.follow_player = if step == 0 { !st.follow_player } else { step > 0 };
                if st.follow_player
                    && let Some(t) = crate::trainer::map_telemetry()
                {
                    st.center = clamp_center(game_to_map(t.player[0], t.player[1]));
                }
            });
            Outcome::Quiet
        }
        Row::Style => {
            with_state(|st| st.night = !st.night);
            Outcome::Quiet
        }
        Row::Category => {
            let total = catalog().kind_order.len() + 1;
            with_state(|st| {
                let d = if step < 0 { total - 1 } else { 1 };
                st.category_pick = (st.category_pick + d) % total;
                rebuild_filter(st);
                if let Some(&first) = st.filtered.first() {
                    st.selected_poi = Some(first);
                    st.custom_pin = None;
                    let p = &catalog().pois[first];
                    if !st.follow_player {
                        st.center = clamp_center([p.x, p.y]);
                    }
                }
            });
            Outcome::Quiet
        }
        Row::Search => {
            if step == 0 {
                Outcome::OpenSearch
            } else {
                apply_search("");
                Outcome::Quiet
            }
        }
        Row::Zoom => {
            with_state(|st| {
                let factor = if step < 0 { 1.0 / 1.35 } else { 1.35 };
                st.zoom = (st.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            });
            Outcome::Quiet
        }
        Row::Fullscreen => {
            page::open_from_f1();
            Outcome::Quiet
        }
        Row::Teleport => teleport_to_target(),
        Row::OpenWeb => {
            let url = web_url();
            open_url(&url);
            Outcome::Note(i18n::text("map.done.opened_web").to_owned())
        }
        Row::Poi(idx) => {
            preview_row(Row::Poi(idx));
            if step == 0 {
                teleport_to_target()
            } else {
                Outcome::Quiet
            }
        }
    }
}

fn target_name(st: &State, cat: &Catalog, tel: Option<crate::trainer::MapTelemetry>, pt: bool) -> Option<String> {
    if let Some(idx) = st.selected_poi
        && let Some(p) = cat.pois.get(idx)
    {
        return Some(if pt { p.name_pt.clone() } else { p.name_en.clone() });
    }
    if let Some([mx, my]) = st.custom_pin {
        let [gx, gy] = map_to_game(mx, my);
        return Some(format!("X {:.0}, Y {:.0}", gx, gy));
    }
    if let Some(t) = tel
        && t.waypoint.is_some()
    {
        return Some(i18n::text("map.target.waypoint").to_owned());
    }
    None
}

pub(crate) fn teleport_to_target() -> Outcome {
    let tel = crate::trainer::map_telemetry();
    let target = with_state(|st| {
        if let Some(idx) = st.selected_poi
            && let Some(p) = catalog().pois.get(idx)
        {
            return Some(map_to_game(p.x, p.y));
        }
        if let Some([mx, my]) = st.custom_pin {
            return Some(map_to_game(mx, my));
        }
        tel.and_then(|t| t.waypoint)
    });
    let Some([gx, gy]) = target else {
        return Outcome::Note(i18n::text("map.done.no_target").to_owned());
    };
    Outcome::Note(i18n::text(crate::trainer::request_map_teleport(gx, gy)).to_owned())
}

pub(crate) fn web_url() -> String {
    with_state(|st| {
        let leaflet_z = st.zoom.max(0.5).log2().clamp(-1.0, 5.0);
        let style = if st.night { "night" } else { "day" };
        let lang = if is_portuguese() { "pt-BR" } else { "en" };
        if let Some(idx) = st.selected_poi
            && let Some(p) = catalog().pois.get(idx)
        {
            return format!("{WEB_BASE_URL}?lang={lang}&style={style}&id={}&view={:.1}/{:.1}/{:.1}", p.id, leaflet_z.max(2.0), p.x, p.y);
        }
        format!("{WEB_BASE_URL}?lang={lang}&style={style}&view={:.1}/{:.1}/{:.1}", leaflet_z, st.center[0], st.center[1])
    })
}

fn open_url(url: &str) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            verb: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, target) = (wide("open"), wide(url));
    // SAFETY: null-terminated UTF-16 strings outliving the call; opening a standard HTTPS URL.
    unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
    }
}

// --- Fullscreen Atlas Helpers & Mouse/Drag Interactions ------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PoiRowInfo {
    pub poi_idx: usize,
    pub name: String,
    pub kind_name: String,
    pub rgb: [u8; 3],
    pub dist_meters: Option<i32>,
    pub x: f32,
    pub y: f32,
}

#[inline]
pub(crate) fn map_k_for_size(dst_h: u32) -> f32 {
    (dst_h as f32 / 1080.0).max(0.55)
}

#[inline]
pub(crate) fn screen_coords(snap: &MapCanvasData, dst_w: u32, dst_h: u32, k: f32, mx: f32, my: f32) -> [f32; 2] {
    let px_per_unit = (snap.zoom * k).max(0.4);
    let mid_x = dst_w as f32 * 0.5;
    let mid_y = dst_h as f32 * 0.5;
    [mid_x + (mx - snap.center[0]) * px_per_unit, mid_y + (my - snap.center[1]) * px_per_unit]
}

/// Frames the full Leonida island cleanly inside `[left_panel_px .. dst_w] x [0 .. dst_h]`.
pub(crate) fn fit_island(dst_w: u32, dst_h: u32, left_panel_px: u32) {
    let k = map_k_for_size(dst_h);
    let span_x = (TILE_MAX_X - TILE_MIN_X) + 28.0;
    let span_y = (TILE_MAX_Y - TILE_MIN_Y) + 32.0;
    let avail_w = (dst_w.saturating_sub(left_panel_px) as f32 - 48.0).max(300.0);
    let avail_h = (dst_h as f32 - 110.0).max(260.0);
    let ideal_ppu = (avail_w / span_x).min(avail_h / span_y).max(0.45);
    with_state(|st| {
        st.follow_player = false;
        st.zoom = (ideal_ppu / k).clamp(MIN_ZOOM, MAX_ZOOM);
        let actual_ppu = (st.zoom * k).max(0.4);
        st.center = clamp_center([DEFAULT_CENTER[0] - (left_panel_px as f32 * 0.5) / actual_ppu, DEFAULT_CENTER[1]]);
    });
}

pub(crate) fn pan_by_screen_delta(dx_px: f32, dy_px: f32, dst_h: u32) {
    let k = map_k_for_size(dst_h);
    with_state(|st| {
        let ppu = (st.zoom * k).max(0.4);
        st.follow_player = false;
        st.center = clamp_center([st.center[0] + dx_px / ppu, st.center[1] + dy_px / ppu]);
    });
}

pub(crate) fn zoom_by(factor: f32) {
    with_state(|st| {
        st.zoom = (st.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    });
}

pub(crate) fn toggle_night() -> bool {
    with_state(|st| {
        st.night = !st.night;
        st.night
    })
}

pub(crate) fn toggle_follow_player() -> bool {
    let tel = crate::trainer::map_telemetry();
    with_state(|st| {
        st.follow_player = !st.follow_player;
        if st.follow_player
            && let Some(t) = tel
        {
            st.center = clamp_center(game_to_map(t.player[0], t.player[1]));
        }
        st.follow_player
    })
}

pub(crate) fn step_category(delta: isize) {
    let total = catalog().kind_order.len() + 1;
    with_state(|st| {
        st.category_pick = if delta < 0 {
            (st.category_pick + total - 1) % total
        } else {
            (st.category_pick + 1) % total
        };
        rebuild_filter(st);
        if let Some(&first) = st.filtered.first() {
            st.selected_poi = Some(first);
            st.custom_pin = None;
            if !st.follow_player {
                let p = &catalog().pois[first];
                st.center = clamp_center([p.x, p.y]);
            }
        } else {
            st.selected_poi = None;
        }
    });
}

pub(crate) fn search_query() -> String {
    with_state(|st| st.search.clone())
}

pub(crate) fn set_search_query(q: &str) {
    apply_search(q);
}

#[inline]
pub(crate) fn screen_to_map_coords(snap: &MapCanvasData, dst_w: u32, dst_h: u32, k: f32, sx: f32, sy: f32) -> [f32; 2] {
    let px_per_unit = (snap.zoom * k).max(0.4);
    let mid_x = dst_w as f32 * 0.5;
    let mid_y = dst_h as f32 * 0.5;
    [snap.center[0] + (sx - mid_x) / px_per_unit, snap.center[1] + (sy - mid_y) / px_per_unit]
}

pub(crate) fn zoom_at_screen_point(factor: f32, dst_w: u32, dst_h: u32, sx: f32, sy: f32) {
    let k = map_k_for_size(dst_h);
    let mid_x = dst_w as f32 * 0.5;
    let mid_y = dst_h as f32 * 0.5;
    with_state(|st| {
        let old_ppu = (st.zoom * k).max(0.4);
        let anchor_mx = st.center[0] + (sx - mid_x) / old_ppu;
        let anchor_my = st.center[1] + (sy - mid_y) / old_ppu;
        st.zoom = (st.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let new_ppu = (st.zoom * k).max(0.4);
        st.center = clamp_center([anchor_mx - (sx - mid_x) / new_ppu, anchor_my - (sy - mid_y) / new_ppu]);
    });
}

#[inline]
pub(crate) fn pin_hit_radius_px(zoom: f32, k: f32, coarse_crosshair: bool) -> f32 {
    if coarse_crosshair {
        11.0 * k
    } else if zoom >= 2.5 {
        6.5 * k
    } else {
        4.8 * k
    }
}

/// Returns `(poi_idx, name, kind_name)` if a visible POI pin sits within `radius_px` of screen `(sx, sy)`.
pub(crate) fn poi_near_screen_point(
    snap: &MapCanvasData,
    dst_w: u32,
    dst_h: u32,
    k: f32,
    sx: f32,
    sy: f32,
    radius_px: f32,
) -> Option<(usize, String, String)> {
    let ppu = (snap.zoom * k).max(0.4);
    let cat = catalog();

    let drawn_best = LAST_METRICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|m| {
            m.output_at == (0, 0)
                && (m.center[0] - snap.center[0]).abs() < 0.05
                && (m.center[1] - snap.center[1]).abs() < 0.05
                && (m.px_per_unit - ppu).abs() < 0.05
        })
        .and_then(|m| {
            let r2 = (radius_px * m.k).powi(2);
            m.drawn_pins
                .iter()
                .filter_map(|&(poi_idx, px, py)| {
                    let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                    (d2 <= r2).then_some((poi_idx, d2))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(idx, _)| idx)
        });

    let idx = if let Some(hit) = drawn_best {
        hit
    } else {
        let [mx, my] = screen_to_map_coords(snap, dst_w, dst_h, k, sx, sy);
        let r_map = (radius_px * k) / ppu;
        let r2 = r_map * r_map;
        snap.filtered
            .iter()
            .filter_map(|&idx| {
                let p = cat.pois.get(idx)?;
                let d2 = (p.x - mx).powi(2) + (p.y - my).powi(2);
                (d2 <= r2).then_some((idx, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(idx, _)| idx)?
    };
    let p = cat.pois.get(idx)?;
    let name = if snap.pt { p.name_pt.clone() } else { p.name_en.clone() };
    let kind_name = if snap.pt { p.type_pt.clone() } else { p.type_en.clone() };
    Some((idx, name, kind_name))
}

/// Selects a visible drawn POI near screen `(sx, sy)` or places a custom pin at the exact
/// corresponding map coordinate `[mx, my]`. Returns `(is_poi, was_already_active)`.
pub(crate) fn select_or_pin_at_screen(
    sx: f32,
    sy: f32,
    dst_w: u32,
    dst_h: u32,
    coarse_crosshair: bool,
) -> (bool, bool) {
    let snap = snapshot();
    let k = map_k_for_size(dst_h);
    let ppu = (snap.zoom * k).max(0.4);
    let [mx, my] = screen_to_map_coords(&snap, dst_w, dst_h, k, sx, sy);
    let hit_px = pin_hit_radius_px(snap.zoom, k, coarse_crosshair);

    // Prefer exact hit-testing against actually rendered visible pins so hidden decluttered
    // POIs never steal clicks or double-click teleports away from the exact clicked coordinate.
    let drawn_hit = LAST_METRICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|m| {
            m.output_at == (0, 0)
                && (m.center[0] - snap.center[0]).abs() < 0.05
                && (m.center[1] - snap.center[1]).abs() < 0.05
                && (m.px_per_unit - ppu).abs() < 0.05
        })
        .and_then(|m| {
            let r2 = hit_px * hit_px;
            m.drawn_pins
                .iter()
                .filter_map(|&(poi_idx, px, py)| {
                    let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                    (d2 <= r2).then_some((poi_idx, d2))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(idx, _)| idx)
        });

    let snap_r_units = hit_px / ppu;
    let near_poi = drawn_hit.or_else(|| {
        let cat = catalog();
        let r2 = snap_r_units * snap_r_units;
        snap.filtered
            .iter()
            .filter_map(|&idx| {
                let p = cat.pois.get(idx)?;
                let d2 = (p.x - mx).powi(2) + (p.y - my).powi(2);
                (d2 <= r2).then_some((idx, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(idx, _)| idx)
    });

    select_poi_or_pin(mx, my, near_poi)
}

pub(crate) fn format_cluster_count(n: usize) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f32 / 1000.0)
    } else {
        n.to_string()
    }
}

pub(crate) fn last_clusters() -> Vec<ClusterBubble> {
    LAST_METRICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|m| m.drawn_clusters.clone())
        .unwrap_or_default()
}

pub(crate) fn cluster_near_screen_point(
    snap: &MapCanvasData,
    _dst_w: u32,
    _dst_h: u32,
    k: f32,
    sx: f32,
    sy: f32,
) -> Option<ClusterBubble> {
    let ppu = (snap.zoom * k).max(0.4);
    LAST_METRICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|m| {
            m.output_at == (0, 0)
                && (m.center[0] - snap.center[0]).abs() < 0.05
                && (m.center[1] - snap.center[1]).abs() < 0.05
                && (m.px_per_unit - ppu).abs() < 0.05
        })
        .and_then(|m| {
            m.drawn_clusters
                .iter()
                .filter_map(|cl| {
                    let r = cl.r_px + 4.0 * k;
                    let d2 = (cl.sx - sx).powi(2) + (cl.sy - sy).powi(2);
                    (d2 <= r * r).then_some((*cl, d2))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(cl, _)| cl)
        })
}

pub(crate) fn zoom_to_cluster(cluster: &ClusterBubble, dst_w: u32, dst_h: u32, left_panel_px: u32) {
    let k = map_k_for_size(dst_h);
    let avail_w = (dst_w.saturating_sub(left_panel_px) as f32).max(200.0);
    let avail_h = (dst_h as f32).max(200.0);
    let span_x = (cluster.max_m[0] - cluster.min_m[0]).max(6.0);
    let span_y = (cluster.max_m[1] - cluster.min_m[1]).max(6.0);
    let target_ppu = (avail_w * 0.55 / span_x).min(avail_h * 0.55 / span_y);
    let mid_x = (cluster.min_m[0] + cluster.max_m[0]) * 0.5;
    let mid_y = (cluster.min_m[1] + cluster.max_m[1]) * 0.5;
    with_state(|st| {
        let desired_zoom = (target_ppu / k).max(st.zoom * 1.9).max(CLUSTER_BELOW_ZOOM + 0.35);
        st.zoom = desired_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let new_ppu = (st.zoom * k).max(0.4);
        st.follow_player = false;
        st.selected_poi = None;
        st.custom_pin = None;
        st.center = clamp_center([mid_x - (left_panel_px as f32 * 0.5) / new_ppu, mid_y]);
    });
}

fn select_poi_or_pin(mx: f32, my: f32, near_poi: Option<usize>) -> (bool, bool) {
    with_state(|st| {
        st.follow_player = false;
        if let Some(idx) = near_poi {
            if st.selected_poi == Some(idx) {
                return (true, true);
            }
            st.selected_poi = Some(idx);
            st.custom_pin = None;
            return (true, false);
        }
        let target_pin = [mx.clamp(0.0, 1024.0), my.clamp(0.0, 1024.0)];
        let was_near = st.custom_pin.is_some_and(|[cx, cy]| {
            (cx - target_pin[0]).hypot(cy - target_pin[1]) <= (2.5 / st.zoom.max(0.5)).max(0.15)
        });
        st.selected_poi = None;
        st.custom_pin = Some(target_pin);
        (false, was_near)
    })
}

pub(crate) fn focus_poi(poi_idx: usize, dst_w: u32, dst_h: u32, left_panel_px: u32) {
    let Some(p) = catalog().pois.get(poi_idx) else { return };
    let k = map_k_for_size(dst_h);
    with_state(|st| {
        st.selected_poi = Some(poi_idx);
        st.custom_pin = None;
        st.follow_player = false;
        let _ = dst_w;
        let ppu = (st.zoom * k).max(0.4);
        st.center = clamp_center([p.x - (left_panel_px as f32 * 0.5) / ppu, p.y]);
    });
}

pub(crate) fn clear_target() {
    with_state(|st| {
        st.selected_poi = None;
        st.custom_pin = None;
    });
}

pub(crate) fn begin_drag(output_pt: (u32, u32)) {
    with_state(|st| {
        st.drag_last_out = Some((output_pt.0 as i32, output_pt.1 as i32));
    });
}

pub(crate) fn fullscreen_summary(
    snap: &MapCanvasData,
    offset: usize,
    limit: usize,
) -> (String, usize, Vec<PoiRowInfo>, Option<String>, Option<String>, bool) {
    let cat = catalog();
    let cat_label = match snap.kind_filter {
        None => format!("{} ({})", i18n::text("map.category.all"), cat.pois.len()),
        Some(ki) => {
            let k = &cat.kinds[ki];
            let name = if snap.pt { &k.name_pt } else { &k.name_en };
            format!("{name} ({})", k.count)
        }
    };
    let total = snap.filtered.len();
    let start = offset.min(total);
    let end = (start + limit).min(total);
    let player_map = snap.player.map(|pl| game_to_map(pl[0], pl[1]));
    let rows = snap.filtered[start..end]
        .iter()
        .filter_map(|&idx| {
            let p = cat.pois.get(idx)?;
            let k = cat.kinds.get(usize::from(p.kind_idx))?;
            let dist_meters = player_map.map(|[px, py]| ((p.x - px).hypot(p.y - py) * 32.0).round() as i32);
            Some(PoiRowInfo {
                poi_idx: idx,
                name: if snap.pt { p.name_pt.clone() } else { p.name_en.clone() },
                kind_name: if snap.pt { p.type_pt.clone() } else { p.type_en.clone() },
                rgb: k.rgb,
                dist_meters,
                x: p.x,
                y: p.y,
            })
        })
        .collect();

    let (target_title, target_sub, clearable) = if let Some(idx) = snap.selected_poi
        && let Some(p) = cat.pois.get(idx)
    {
        let k_name = cat.kinds.get(usize::from(p.kind_idx)).map_or("", |k| if snap.pt { &k.name_pt } else { &k.name_en });
        let dist = player_map
            .map(|[px, py]| format!("  -  {} m", ((p.x - px).hypot(p.y - py) * 32.0).round() as i32))
            .unwrap_or_default();
        (
            Some(if snap.pt { p.name_pt.clone() } else { p.name_en.clone() }),
            Some(format!("{k_name}  ({:.0}, {:.0}){dist}", p.x, p.y)),
            true,
        )
    } else if let Some([mx, my]) = snap.custom_pin {
        let [gx, gy] = map_to_game(mx, my);
        let title = if snap.pt { "Marcador personalizado" } else { "Custom Pin" };
        (Some(title.to_owned()), Some(format!("Atlas ({mx:.0}, {my:.0})  |  Mundo ({gx:.0}, {gy:.0})")), true)
    } else if let Some([wx, wy]) = snap.waypoint {
        let title = if snap.pt { "Marcador do Jogo (Waypoint)" } else { "Game Waypoint" };
        (Some(title.to_owned()), Some(format!("Atlas ({wx:.0}, {wy:.0})")), false)
    } else {
        (None, None, false)
    };

    (cat_label, total, rows, target_title, target_sub, clearable)
}

// --- Mouse & Drag / Wheel Interactions -----------------------------------------------------------------------------

fn canvas_point_from_output(m: &ViewMetrics, (ox, oy): (u32, u32)) -> Option<(f32, f32)> {
    let cx = ox as i32 - m.output_at.0 as i32;
    let cy = oy as i32 - m.output_at.1 as i32;
    let [x0, y0, x1, y1] = m.canvas_rect;
    (cx >= x0 && cx < x1 && cy >= y0 && cy < y1).then_some((cx as f32, cy as f32))
}

pub(crate) fn on_canvas_click(output_pt: (u32, u32), ctrl_or_dbl: bool) -> Option<String> {
    let m = LAST_METRICS.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
    let (cx, cy) = canvas_point_from_output(&m, output_pt)?;
    let zoom_est = (m.px_per_unit / m.k.max(0.1)).max(0.4);
    let hit_px = pin_hit_radius_px(zoom_est, m.k, false);
    let hit_r2 = hit_px * hit_px;
    let best_pin = m
        .drawn_pins
        .iter()
        .filter_map(|&(poi_idx, px, py)| {
            let d2 = (px - cx).powi(2) + (py - cy).powi(2);
            (d2 <= hit_r2).then_some((poi_idx, d2))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);

    let [x0, y0, x1, y1] = m.canvas_rect;
    let mid_x = (x0 + x1) as f32 * 0.5;
    let mid_y = (y0 + y1) as f32 * 0.5;
    let mx = m.center[0] + (cx - mid_x) / m.px_per_unit;
    let my = m.center[1] + (cy - mid_y) / m.px_per_unit;

    if best_pin.is_none() && !ctrl_or_dbl
        && let Some(cl) = m
            .drawn_clusters
            .iter()
            .filter_map(|cl| {
                let r = cl.r_px + 4.0 * m.k;
                let d2 = (cl.sx - cx).powi(2) + (cl.sy - cy).powi(2);
                (d2 <= r * r).then_some((*cl, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(cl, _)| cl)
    {
        zoom_to_cluster(&cl, (x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32, 0);
        with_state(|st| {
            st.drag_last_out = Some((output_pt.0 as i32, output_pt.1 as i32));
        });
        return None;
    }

    with_state(|st| {
        st.follow_player = false;
        if let Some(poi_idx) = best_pin {
            st.selected_poi = Some(poi_idx);
            st.custom_pin = None;
        } else {
            st.selected_poi = None;
            st.custom_pin = Some([mx.clamp(0.0, 1024.0), my.clamp(0.0, 1024.0)]);
        }
        st.drag_last_out = Some((output_pt.0 as i32, output_pt.1 as i32));
    });

    if ctrl_or_dbl {
        if let Outcome::Note(msg) = teleport_to_target() {
            return Some(msg);
        }
    }
    None
}

pub(crate) fn on_canvas_drag(output_pt: Option<(u32, u32)>, button_down: bool) -> bool {
    if !button_down {
        return with_state(|st| st.drag_last_out.take().is_some());
    }
    let Some(pt) = output_pt else { return false };
    let m = LAST_METRICS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let Some(m) = m else { return false };
    let cur = (pt.0 as i32, pt.1 as i32);
    with_state(|st| {
        let Some(prev) = st.drag_last_out else {
            if canvas_point_from_output(&m, pt).is_some() {
                st.drag_last_out = Some(cur);
            }
            return false;
        };
        let dx = (cur.0 - prev.0) as f32;
        let dy = (cur.1 - prev.1) as f32;
        if dx.abs() < 1.0 && dy.abs() < 1.0 {
            return false;
        }
        st.drag_last_out = Some(cur);
        st.follow_player = false;
        st.center = clamp_center([st.center[0] - dx / m.px_per_unit, st.center[1] - dy / m.px_per_unit]);
        true
    })
}

pub(crate) fn on_canvas_wheel(output_pt: (u32, u32), delta: i32) -> bool {
    let m = LAST_METRICS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let Some(m) = m else { return false };
    let Some((cx, cy)) = canvas_point_from_output(&m, output_pt) else { return false };
    let [x0, y0, x1, y1] = m.canvas_rect;
    let mid_x = (x0 + x1) as f32 * 0.5;
    let mid_y = (y0 + y1) as f32 * 0.5;
    let anchor_mx = m.center[0] + (cx - mid_x) / m.px_per_unit;
    let anchor_my = m.center[1] + (cy - mid_y) / m.px_per_unit;
    let factor = if delta > 0 { 1.24 } else { 1.0 / 1.24 };

    with_state(|st| {
        let next_zoom = (st.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = next_zoom / st.zoom.max(0.01);
        st.zoom = next_zoom;
        let new_px_per_unit = m.px_per_unit * ratio;
        st.follow_player = false;
        st.center = clamp_center([
            anchor_mx - (cx - mid_x) / new_px_per_unit,
            anchor_my - (cy - mid_y) / new_px_per_unit,
        ]);
    });
    true
}

// --- Software Rasterizer into Canvas BGRA Buffer -------------------------------------------------------------------

#[inline]
fn blend_px(buf: &mut [u8], w: i32, h: i32, x: i32, y: i32, rgb: [u8; 3], a: u8) {
    if x < 0 || y < 0 || x >= w || y >= h || a == 0 {
        return;
    }
    let idx = (y * w + x) as usize * 4;
    if a == 255 {
        buf[idx] = rgb[2];
        buf[idx + 1] = rgb[1];
        buf[idx + 2] = rgb[0];
        buf[idx + 3] = 255;
        return;
    }
    let alpha = u16::from(a);
    let inv = 255 - alpha;
    buf[idx] = ((u16::from(buf[idx]) * inv + u16::from(rgb[2]) * alpha) / 255) as u8;
    buf[idx + 1] = ((u16::from(buf[idx + 1]) * inv + u16::from(rgb[1]) * alpha) / 255) as u8;
    buf[idx + 2] = ((u16::from(buf[idx + 2]) * inv + u16::from(rgb[0]) * alpha) / 255) as u8;
    buf[idx + 3] = 255;
}

fn fill_circle_aa(buf: &mut [u8], w: i32, h: i32, clip: [i32; 4], cx: f32, cy: f32, r: f32, rgb: [u8; 3], alpha: f32) {
    let min_x = (cx - r - 1.0).floor() as i32;
    let max_x = (cx + r + 1.0).ceil() as i32;
    let min_y = (cy - r - 1.0).floor() as i32;
    let max_y = (cy + r + 1.0).ceil() as i32;
    for y in min_y.max(clip[1])..=max_y.min(clip[3] - 1) {
        for x in min_x.max(clip[0])..=max_x.min(clip[2] - 1) {
            let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            let cov = (r + 0.5 - d).clamp(0.0, 1.0) * alpha;
            if cov > 0.01 {
                blend_px(buf, w, h, x, y, rgb, (cov * 255.0).round() as u8);
            }
        }
    }
}

fn ring_aa(buf: &mut [u8], w: i32, h: i32, clip: [i32; 4], cx: f32, cy: f32, r: f32, thick: f32, rgb: [u8; 3], alpha: f32) {
    let half = thick * 0.5;
    let outer = r + half + 1.0;
    let min_x = (cx - outer).floor() as i32;
    let max_x = (cx + outer).ceil() as i32;
    let min_y = (cy - outer).floor() as i32;
    let max_y = (cy + outer).ceil() as i32;
    for y in min_y.max(clip[1])..=max_y.min(clip[3] - 1) {
        for x in min_x.max(clip[0])..=max_x.min(clip[2] - 1) {
            let dist = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - r).abs();
            let cov = (half + 0.6 - dist).clamp(0.0, 1.0) * alpha;
            if cov > 0.01 {
                blend_px(buf, w, h, x, y, rgb, (cov * 255.0).round() as u8);
            }
        }
    }
}

fn draw_line(buf: &mut [u8], w: i32, h: i32, clip: [i32; 4], p0: [f32; 2], p1: [f32; 2], rgb: [u8; 3], alpha: u8, dashed: bool) {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let steps = dx.abs().max(dy.abs()).ceil() as i32;
    if steps <= 0 || steps > 4000 {
        return;
    }
    for i in 0..=steps {
        if dashed && (i / 6) % 2 == 1 {
            continue;
        }
        let t = i as f32 / steps as f32;
        let x = (p0[0] + dx * t).round() as i32;
        let y = (p0[1] + dy * t).round() as i32;
        if x >= clip[0] && x < clip[2] && y >= clip[1] && y < clip[3] {
            blend_px(buf, w, h, x, y, rgb, alpha);
            blend_px(buf, w, h, x + 1, y, rgb, alpha / 2);
            blend_px(buf, w, h, x, y + 1, rgb, alpha / 2);
        }
    }
}

fn draw_player_arrow(buf: &mut [u8], w: i32, h: i32, clip: [i32; 4], cx: f32, cy: f32, heading_deg: f32, k: f32) {
    // Title yaw: 0 = North (-Y on map), +90 = West (-X) or East (+X). Check game +Z rotation: North = 0, West = +90 -> map angle:
    let rad = heading_deg.to_radians();
    let dir_x = -rad.sin();
    let dir_y = -rad.cos();
    let right_x = -dir_y;
    let right_y = dir_x;
    let sz = (11.0 * k).max(8.0);
    let tip = [cx + dir_x * sz, cy + dir_y * sz];
    let left = [cx - dir_x * sz * 0.65 - right_x * sz * 0.65, cy - dir_y * sz * 0.65 - right_y * sz * 0.65];
    let right = [cx - dir_x * sz * 0.65 + right_x * sz * 0.65, cy - dir_y * sz * 0.65 + right_y * sz * 0.65];
    let tail = [cx - dir_x * sz * 0.25, cy - dir_y * sz * 0.25];

    fill_circle_aa(buf, w, h, clip, cx, cy, sz * 1.15, [64, 224, 255], 0.24);
    let pts = [tip, left, tail, right];
    let min_x = pts.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor() as i32 - 2;
    let max_x = pts.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as i32 + 2;
    let min_y = pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor() as i32 - 2;
    let max_y = pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as i32 + 2;

    let tri = |px: f32, py: f32, a: [f32; 2], b: [f32; 2], c: [f32; 2]| -> bool {
        let s = |u: [f32; 2], v: [f32; 2]| (px - v[0]) * (u[1] - v[1]) - (u[0] - v[0]) * (py - v[1]);
        let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
        !(d1 < 0.0 || d2 < 0.0 || d3 < 0.0) || !(d1 > 0.0 || d2 > 0.0 || d3 > 0.0)
    };
    for y in min_y.max(clip[1])..=max_y.min(clip[3] - 1) {
        for x in min_x.max(clip[0])..=max_x.min(clip[2] - 1) {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            if tri(fx, fy, tip, left, tail) || tri(fx, fy, tip, tail, right) {
                blend_px(buf, w, h, x, y, [78, 240, 255], 255);
            }
        }
    }
    for e in [(tip, left), (left, tail), (tail, right), (right, tip)] {
        draw_line(buf, w, h, clip, e.0, e.1, [12, 16, 28], 240, false);
    }
}

fn draw_pin_aa(
    buf: &mut [u8],
    w: i32,
    h: i32,
    clip: [i32; 4],
    cx: f32,
    cy: f32,
    r_inner: f32,
    border: f32,
    rgb: [u8; 3],
) {
    let r_outer = r_inner + border;
    let min_x = (cx - r_outer - 1.0).floor() as i32;
    let max_x = (cx + r_outer + 1.0).ceil() as i32;
    let min_y = (cy - r_outer - 1.0).floor() as i32;
    let max_y = (cy + r_outer + 1.0).ceil() as i32;
    for y in min_y.max(clip[1])..=max_y.min(clip[3] - 1) {
        for x in min_x.max(clip[0])..=max_x.min(clip[2] - 1) {
            let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            let cov_outer = (r_outer + 0.5 - d).clamp(0.0, 1.0) * 0.92;
            if cov_outer <= 0.01 {
                continue;
            }
            let cov_inner = (r_inner + 0.5 - d).clamp(0.0, 1.0);
            if cov_inner >= 0.99 {
                blend_px(buf, w, h, x, y, rgb, 255);
            } else {
                blend_px(buf, w, h, x, y, [12, 16, 26], (cov_outer * 255.0).round() as u8);
                if cov_inner > 0.01 {
                    blend_px(buf, w, h, x, y, rgb, (cov_inner * 255.0).round() as u8);
                }
            }
        }
    }
}

#[inline]
fn cluster_outer_radius_px(count: usize, r_pin: f32, k: f32) -> f32 {
    if count <= 1 {
        r_pin + 1.4 * k
    } else {
        (14.0 + (count as f32).log2().clamp(0.0, 10.0) * 1.45) * k + 2.5 * k
    }
}

/// Draws map tiles, grid, pins, target ring, route line and player arrow directly into `dst_bgra`,
/// recording `ViewMetrics` for subsequent mouse/wheel interaction.
pub(crate) fn rasterize_into(
    dst_bgra: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    rect: [i32; 4],
    output_at: (u32, u32),
    k: f32,
    snap: &MapCanvasData,
) {
    let [x0, y0, x1, y1] = [rect[0].max(0), rect[1].max(0), rect[2].min(dst_w as i32), rect[3].min(dst_h as i32)];
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let clip = [x0, y0, x1, y1];
    let (w, h) = (dst_w as i32, dst_h as i32);
    let px_per_unit = (snap.zoom * k).max(0.4);
    let mid_x = (x0 + x1) as f32 * 0.5;
    let mid_y = (y0 + y1) as f32 * 0.5;

    let overview = base_image(snap.night);
    let ocean = if let Some(img) = overview {
        let p = (4 * img.width as usize + 4) * 4;
        if p + 2 < img.bgra.len() {
            [img.bgra[p + 2], img.bgra[p + 1], img.bgra[p]]
        } else if snap.night {
            [5, 12, 26]
        } else {
            [26, 82, 112]
        }
    } else if snap.night {
        [5, 12, 26]
    } else {
        [26, 82, 112]
    };

    // 1. Base map satellite imagery: multi-zoom high-res `leonida_map.pak` (up to z=4 = 64 px/unit) or `2688x2560` overview
    let target_z: u8 = if px_per_unit > 34.0 {
        4
    } else if px_per_unit > 17.5 {
        3
    } else if px_per_unit > 8.8 {
        2
    } else if px_per_unit > 4.4 {
        1
    } else {
        0
    };

    let mut used_tiles = false;
    if target_z > 0
        && let Some(pack_lock) = tile_pack()
    {
        let tile_units = 256.0 / f32::from(1u16 << target_z);
        let tile_scale = TILE_IMG_PX / tile_units;
        let map_left = snap.center[0] + (x0 as f32 + 0.5 - mid_x) / px_per_unit;
        let map_right = snap.center[0] + (x1 as f32 - 0.5 - mid_x) / px_per_unit;
        let map_top = snap.center[1] + (y0 as f32 + 0.5 - mid_y) / px_per_unit;
        let map_bot = snap.center[1] + (y1 as f32 - 0.5 - mid_y) / px_per_unit;
        let tx0 = (map_left / tile_units).floor() as i32;
        let tx1 = (map_right / tile_units).floor() as i32;
        let ty0 = (map_top / tile_units).floor() as i32;
        let ty1 = (map_bot / tile_units).floor() as i32;
        let cols = (tx1 - tx0 + 1).max(0) as usize;
        let rows_cnt = (ty1 - ty0 + 1).max(0) as usize;

        if cols > 0 && rows_cnt > 0 && cols * rows_cnt <= 36 {
            let style = u8::from(snap.night);
            let mut grid: Vec<Option<CachedTile>> = vec![None; cols * rows_cnt];
            let mut any_tile = false;
            {
                let mut pack = pack_lock.lock().unwrap_or_else(PoisonError::into_inner);
                for r_i in 0..rows_cnt {
                    for c_i in 0..cols {
                        if let Some(t) = pack.get_tile(style, target_z, tx0 + c_i as i32, ty0 + r_i as i32) {
                            grid[r_i * cols + c_i] = Some(t);
                            any_tile = true;
                        }
                    }
                }
            }
            if any_tile {
                used_tiles = true;
                let bilinear = px_per_unit > tile_scale * 1.15;
                let overview_img = overview;
                let inv_ppu = 1.0 / px_per_unit;
                let inv_tile = 1.0 / tile_units;
                let du_dx = inv_ppu * inv_tile;
                let start_mx = snap.center[0] + (x0 as f32 + 0.5 - mid_x) * inv_ppu;
                let start_u = start_mx * inv_tile;

                for y in y0..y1 {
                    let my = snap.center[1] + (y as f32 + 0.5 - mid_y) * inv_ppu;
                    let v = my * inv_tile;
                    let ty_cur = v.floor() as i32;
                    let row_idx = ty_cur - ty0;
                    let fiy = (v - ty_cur as f32) * TILE_IMG_PX;
                    let row_out = (y * w) as usize * 4;
                    let mut cached_tx = i32::MIN;
                    let mut cached_tile: Option<&CachedTile> = None;
                    let mut u = start_u;

                    for x in x0..x1 {
                        let tx_cur = u.floor() as i32;
                        if tx_cur != cached_tx {
                            cached_tx = tx_cur;
                            let col_idx = tx_cur - tx0;
                            cached_tile = if row_idx >= 0
                                && (row_idx as usize) < rows_cnt
                                && col_idx >= 0
                                && (col_idx as usize) < cols
                            {
                                grid[row_idx as usize * cols + col_idx as usize].as_ref()
                            } else {
                                None
                            };
                        }
                        let at = row_out + (x as usize) * 4;
                        match cached_tile {
                            Some(CachedTile::Flat(bgr)) => {
                                dst_bgra[at] = bgr[0];
                                dst_bgra[at + 1] = bgr[1];
                                dst_bgra[at + 2] = bgr[2];
                                dst_bgra[at + 3] = 255;
                            }
                            Some(CachedTile::Bitmap(timg)) => {
                                let iw = timg.width as i32;
                                let ih = timg.height as i32;
                                let fix = ((u - tx_cur as f32) * TILE_IMG_PX).clamp(0.0, (iw - 1) as f32);
                                let clamped_y = fiy.clamp(0.0, (ih - 1) as f32);
                                let iy0 = clamped_y as i32;
                                let ix0 = fix as i32;
                                let si00 = (iy0 * iw + ix0) as usize * 4;
                                if !bilinear {
                                    dst_bgra[at] = timg.bgra[si00];
                                    dst_bgra[at + 1] = timg.bgra[si00 + 1];
                                    dst_bgra[at + 2] = timg.bgra[si00 + 2];
                                    dst_bgra[at + 3] = 255;
                                } else {
                                    let wx = fix - ix0 as f32;
                                    let wy = clamped_y - iy0 as f32;
                                    let ix1 = (ix0 + 1).min(iw - 1);
                                    let iy1 = (iy0 + 1).min(ih - 1);
                                    let si01 = (iy0 * iw + ix1) as usize * 4;
                                    let si10 = (iy1 * iw + ix0) as usize * 4;
                                    let si11 = (iy1 * iw + ix1) as usize * 4;
                                    let w00 = (1.0 - wx) * (1.0 - wy);
                                    let w01 = wx * (1.0 - wy);
                                    let w10 = (1.0 - wx) * wy;
                                    let w11 = wx * wy;
                                    for c in 0..3 {
                                        dst_bgra[at + c] = (timg.bgra[si00 + c] as f32 * w00
                                            + timg.bgra[si01 + c] as f32 * w01
                                            + timg.bgra[si10 + c] as f32 * w10
                                            + timg.bgra[si11 + c] as f32 * w11)
                                            .round() as u8;
                                    }
                                    dst_bgra[at + 3] = 255;
                                }
                            }
                            None => {
                                let mx = u * tile_units;
                                if mx >= TILE_MIN_X && mx < TILE_MAX_X && my >= TILE_MIN_Y && my < TILE_MAX_Y
                                    && let Some(ov) = overview_img
                                {
                                    let ox = (((mx - TILE_MIN_X) * IMG_SCALE) as i32).clamp(0, ov.width as i32 - 1);
                                    let oy = (((my - TILE_MIN_Y) * IMG_SCALE) as i32).clamp(0, ov.height as i32 - 1);
                                    let si = (oy * ov.width as i32 + ox) as usize * 4;
                                    dst_bgra[at..at + 3].copy_from_slice(&ov.bgra[si..si + 3]);
                                    dst_bgra[at + 3] = 255;
                                } else {
                                    dst_bgra[at] = ocean[2];
                                    dst_bgra[at + 1] = ocean[1];
                                    dst_bgra[at + 2] = ocean[0];
                                    dst_bgra[at + 3] = 255;
                                }
                            }
                        }
                        u += du_dx;
                    }
                }
            }
        }
    }

    if !used_tiles {
        if let Some(img) = overview {
            let iw = img.width as i32;
            let ih = img.height as i32;
            let inv_scale = IMG_SCALE / px_per_unit;
            let origin_ix = (snap.center[0] - TILE_MIN_X) * IMG_SCALE - (mid_x - x0 as f32) * inv_scale;
            let mut fiy = (snap.center[1] + (y0 as f32 + 0.5 - mid_y) / px_per_unit - TILE_MIN_Y) * IMG_SCALE;
            let bilinear = px_per_unit > IMG_SCALE * 1.15;

            for y in y0..y1 {
                let row_out = (y * w) as usize * 4;
                if fiy < 0.0 || fiy >= (ih - 1) as f32 {
                    for x in x0..x1 {
                        let at = row_out + (x as usize) * 4;
                        dst_bgra[at] = ocean[2];
                        dst_bgra[at + 1] = ocean[1];
                        dst_bgra[at + 2] = ocean[0];
                        dst_bgra[at + 3] = 255;
                    }
                    fiy += inv_scale;
                    continue;
                }
                let iy0 = fiy as i32;
                let wy = fiy - iy0 as f32;
                let row_src0 = (iy0 * iw) as usize * 4;
                let row_src1 = ((iy0 + 1).min(ih - 1) * iw) as usize * 4;
                let mut fix = origin_ix;

                for x in x0..x1 {
                    let at = row_out + (x as usize) * 4;
                    if fix < 0.0 || fix >= (iw - 1) as f32 {
                        dst_bgra[at] = ocean[2];
                        dst_bgra[at + 1] = ocean[1];
                        dst_bgra[at + 2] = ocean[0];
                        dst_bgra[at + 3] = 255;
                        fix += inv_scale;
                        continue;
                    }
                    let ix0 = fix as i32;
                    let si00 = row_src0 + (ix0 as usize) * 4;
                    if !bilinear {
                        dst_bgra[at] = img.bgra[si00];
                        dst_bgra[at + 1] = img.bgra[si00 + 1];
                        dst_bgra[at + 2] = img.bgra[si00 + 2];
                        dst_bgra[at + 3] = 255;
                    } else {
                        let wx = fix - ix0 as f32;
                        let ix1 = (ix0 + 1).min(iw - 1) as usize * 4;
                        let si01 = row_src0 + ix1;
                        let si10 = row_src1 + (ix0 as usize) * 4;
                        let si11 = row_src1 + ix1;
                        let w00 = (1.0 - wx) * (1.0 - wy);
                        let w01 = wx * (1.0 - wy);
                        let w10 = (1.0 - wx) * wy;
                        let w11 = wx * wy;
                        for c in 0..3 {
                            dst_bgra[at + c] = (img.bgra[si00 + c] as f32 * w00
                                + img.bgra[si01 + c] as f32 * w01
                                + img.bgra[si10 + c] as f32 * w10
                                + img.bgra[si11 + c] as f32 * w11)
                                .round() as u8;
                        }
                        dst_bgra[at + 3] = 255;
                    }
                    fix += inv_scale;
                }
                fiy += inv_scale;
            }
        } else {
            for y in y0..y1 {
                for x in x0..x1 {
                    let at = ((y * w + x) as usize) * 4;
                    dst_bgra[at] = ocean[2];
                    dst_bgra[at + 1] = ocean[1];
                    dst_bgra[at + 2] = ocean[0];
                    dst_bgra[at + 3] = 255;
                }
            }
        }
    }

    // 2. Subtle grid every 100 map units
    let map_left = snap.center[0] - (mid_x - x0 as f32) / px_per_unit;
    let map_right = snap.center[0] + (x1 as f32 - mid_x) / px_per_unit;
    let map_top = snap.center[1] - (mid_y - y0 as f32) / px_per_unit;
    let map_bot = snap.center[1] + (y1 as f32 - mid_y) / px_per_unit;
    let grid_rgb = if snap.night { [255, 255, 255] } else { [14, 24, 42] };
    let start_gx = (map_left / 100.0).ceil() as i32 * 100;
    let end_gx = (map_right / 100.0).floor() as i32 * 100;
    for gmx in (start_gx..=end_gx).step_by(100) {
        let sx = (mid_x + (gmx as f32 - snap.center[0]) * px_per_unit).round() as i32;
        if sx >= x0 && sx < x1 {
            for sy in (y0..y1).step_by(2) {
                blend_px(dst_bgra, w, h, sx, sy, grid_rgb, 24);
            }
        }
    }
    let start_gy = (map_top / 100.0).ceil() as i32 * 100;
    let end_gy = (map_bot / 100.0).floor() as i32 * 100;
    for gmy in (start_gy..=end_gy).step_by(100) {
        let sy = (mid_y + (gmy as f32 - snap.center[1]) * px_per_unit).round() as i32;
        if sy >= y0 && sy < y1 {
            for sx in (x0..x1).step_by(2) {
                blend_px(dst_bgra, w, h, sx, sy, grid_rgb, 24);
            }
        }
    }

    let to_screen = |mx: f32, my: f32| -> [f32; 2] {
        [
            mid_x + (mx - snap.center[0]) * px_per_unit,
            mid_y + (my - snap.center[1]) * px_per_unit,
        ]
    };

    // 3. Clustered overview bubbles (when zoomed out) or full viewport spatial-grid pins (when zoomed in)
    let cat = catalog();
    let r_pin = if snap.zoom >= 8.0 {
        4.2 * k
    } else if snap.zoom >= 3.0 {
        3.6 * k
    } else {
        3.2 * k
    };
    let mut drawn_pins = Vec::<(usize, f32, f32)>::new();
    let mut drawn_clusters = Vec::<ClusterBubble>::new();
    let margin = 12.0 / px_per_unit;
    let vx0 = map_left - margin;
    let vx1 = map_right + margin;
    let vy0 = map_top - margin;
    let vy1 = map_bot + margin;
    let unfiltered = snap.kind_filter.is_none() && snap.search.is_empty();

    if snap.zoom < CLUSTER_BELOW_ZOOM && (snap.filtered.len() > 24 || unfiltered) {
        #[derive(Clone)]
        struct Bucket {
            count: usize,
            sum_x: f32,
            sum_y: f32,
            min_x: f32,
            max_x: f32,
            min_y: f32,
            max_y: f32,
            first_poi: usize,
            kinds: [(u16, u16); 12],
        }
        impl Bucket {
            fn add_kind(&mut self, kind_idx: u16, add: u16) {
                if add == 0 {
                    return;
                }
                let mut empty_slot = None;
                let mut min_slot = 0usize;
                let mut min_cnt = u16::MAX;
                for (i, slot) in self.kinds.iter_mut().enumerate() {
                    if slot.1 == 0 {
                        if empty_slot.is_none() {
                            empty_slot = Some(i);
                        }
                    } else if slot.0 == kind_idx {
                        slot.1 = slot.1.saturating_add(add);
                        return;
                    } else if slot.1 < min_cnt {
                        min_cnt = slot.1;
                        min_slot = i;
                    }
                }
                if let Some(i) = empty_slot {
                    self.kinds[i] = (kind_idx, add);
                } else if add > min_cnt {
                    self.kinds[min_slot] = (kind_idx, add);
                }
            }

            fn merge_from(&mut self, other: &Bucket) {
                self.count += other.count;
                self.sum_x += other.sum_x;
                self.sum_y += other.sum_y;
                self.min_x = self.min_x.min(other.min_x);
                self.max_x = self.max_x.max(other.max_x);
                self.min_y = self.min_y.min(other.min_y);
                self.max_y = self.max_y.max(other.max_y);
                self.first_poi = self.first_poi.min(other.first_poi);
                for &(kind_idx, cnt) in &other.kinds {
                    if cnt > 0 {
                        self.add_kind(kind_idx, cnt);
                    }
                }
            }
        }

        // World-space discrete zoom tiers keep clusters stable across panning while increasing
        // zoomed-out aggregation spacing so fewer bubbles crowd the overview.
        let world_cell = if snap.zoom < 1.15 {
            118.0
        } else if snap.zoom < 1.85 {
            78.0
        } else if snap.zoom < 2.95 {
            46.0
        } else {
            28.0
        };
        let inv_world = 1.0 / world_cell;
        let gather_vx0 = vx0 - world_cell;
        let gather_vx1 = vx1 + world_cell;
        let gather_vy0 = vy0 - world_cell;
        let gather_vy1 = vy1 + world_cell;
        let mut buckets = std::collections::BTreeMap::<(i32, i32), Bucket>::new();

        for &poi_idx in snap.filtered.iter() {
            if Some(poi_idx) == snap.selected_poi {
                continue;
            }
            let p = &cat.pois[poi_idx];
            if p.x < gather_vx0 || p.x > gather_vx1 || p.y < gather_vy0 || p.y > gather_vy1 {
                continue;
            }
            let key = ((p.x * inv_world).floor() as i32, (p.y * inv_world).floor() as i32);
            buckets
                .entry(key)
                .and_modify(|b| {
                    b.count += 1;
                    b.sum_x += p.x;
                    b.sum_y += p.y;
                    b.min_x = b.min_x.min(p.x);
                    b.max_x = b.max_x.max(p.x);
                    b.min_y = b.min_y.min(p.y);
                    b.max_y = b.max_y.max(p.y);
                    b.first_poi = b.first_poi.min(poi_idx);
                    b.add_kind(p.kind_idx, 1);
                })
                .or_insert_with(|| {
                    let mut kinds = [(0u16, 0u16); 12];
                    kinds[0] = (p.kind_idx, 1);
                    Bucket {
                        count: 1,
                        sum_x: p.x,
                        sum_y: p.y,
                        min_x: p.x,
                        max_x: p.x,
                        min_y: p.y,
                        max_y: p.y,
                        first_poi: poi_idx,
                        kinds,
                    }
                });
        }

        // Deterministic multi-pass spatial merge (largest clusters first) so overlapping bubbles
        // or adjacent stray pins never collide or fight over Z-order between repaints.
        let mut clusters: Vec<Bucket> = buckets.into_values().collect();
        for _ in 0..3 {
            clusters.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.first_poi.cmp(&b.first_poi)));
            let mut next = Vec::<Bucket>::with_capacity(clusters.len());
            let mut merged_any = false;
            for b in clusters {
                let bx = b.sum_x / b.count as f32;
                let by = b.sum_y / b.count as f32;
                let br = cluster_outer_radius_px(b.count, r_pin, k);
                let mut best: Option<(usize, f32)> = None;
                for (i, n) in next.iter().enumerate() {
                    let nx = n.sum_x / n.count as f32;
                    let ny = n.sum_y / n.count as f32;
                    let nr = cluster_outer_radius_px(n.count, r_pin, k);
                    let dist_px = (bx - nx).hypot(by - ny) * px_per_unit;
                    let req_sep = if n.count == 1 && b.count == 1 {
                        (nr + br + 18.0 * k).max(32.0 * k)
                    } else if n.count == 1 || b.count == 1 {
                        (nr + br + 22.0 * k).max(60.0 * k)
                    } else {
                        (nr + br + 18.0 * k).max(76.0 * k)
                    };
                    if dist_px < req_sep && best.is_none_or(|(_, bd)| dist_px < bd) {
                        best = Some((i, dist_px));
                    }
                }
                if let Some((idx, _)) = best {
                    next[idx].merge_from(&b);
                    merged_any = true;
                } else {
                    next.push(b);
                }
            }
            clusters = next;
            if !merged_any {
                break;
            }
        }

        // Deterministic canonical draw order (pins first, then smaller-to-larger clusters).
        clusters.sort_unstable_by(|a, b| a.count.cmp(&b.count).then_with(|| a.first_poi.cmp(&b.first_poi)));

        for b in clusters {
            let mx = b.sum_x / b.count as f32;
            let my = b.sum_y / b.count as f32;
            let [cx, cy] = to_screen(mx, my);
            let outer = cluster_outer_radius_px(b.count, r_pin, k);
            if cx + outer < x0 as f32 || cx - outer > x1 as f32 || cy + outer < y0 as f32 || cy - outer > y1 as f32 {
                continue;
            }
            if b.count == 1 {
                let p = &cat.pois[b.first_poi];
                let [sx, sy] = to_screen(p.x, p.y);
                let rgb = cat.kinds[usize::from(p.kind_idx)].rgb;
                draw_pin_aa(dst_bgra, w, h, clip, sx, sy, r_pin, 1.4 * k, rgb);
                drawn_pins.push((b.first_poi, sx, sy));
            } else {
                let top_kind = b.kinds.iter().max_by_key(|x| x.1).map_or(0, |x| x.0);
                let rgb = cat.kinds.get(usize::from(top_kind)).map_or([56, 224, 255], |km| km.rgb);
                let r_px = (14.0 + (b.count as f32).log2().clamp(0.0, 10.0) * 1.45) * k;
                fill_circle_aa(dst_bgra, w, h, clip, cx, cy, r_px + 2.5 * k, [4, 7, 14], 0.72);
                fill_circle_aa(dst_bgra, w, h, clip, cx, cy, r_px, [15, 29, 48], 0.92);
                ring_aa(dst_bgra, w, h, clip, cx, cy, r_px - 1.2 * k, 2.4 * k, rgb, 0.96);
                drawn_clusters.push(ClusterBubble {
                    mx,
                    my,
                    sx: cx,
                    sy: cy,
                    r_px,
                    count: b.count,
                    rgb,
                    min_m: [b.min_x, b.min_y],
                    max_m: [b.max_x, b.max_y],
                });
            }
        }
    } else {
        let mut visible = Vec::<usize>::new();
        if unfiltered && !snap.filtered.is_empty() {
            let gx0 = (vx0 / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
            let gx1 = (vx1 / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
            let gy0 = (vy0 / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
            let gy1 = (vy1 / GRID_CELL_UNITS).floor().clamp(0.0, (GRID_DIM - 1) as f32) as usize;
            for gy in gy0..=gy1 {
                let row_off = gy * GRID_DIM;
                for gx in gx0..=gx1 {
                    for &poi_idx in &cat.grid[row_off + gx] {
                        if Some(poi_idx) == snap.selected_poi {
                            continue;
                        }
                        let p = &cat.pois[poi_idx];
                        if p.x < vx0 || p.x > vx1 || p.y < vy0 || p.y > vy1 {
                            continue;
                        }
                        visible.push(poi_idx);
                    }
                }
            }
        } else {
            for &poi_idx in snap.filtered.iter() {
                if Some(poi_idx) == snap.selected_poi {
                    continue;
                }
                let p = &cat.pois[poi_idx];
                if p.x < vx0 || p.x > vx1 || p.y < vy0 || p.y > vy1 {
                    continue;
                }
                visible.push(poi_idx);
            }
        }
        visible.sort_unstable();
        visible.dedup();

        // Only fold identical stacked sub-pixel coordinates (~1.5px) so all visible viewport
        // POIs appear together cleanly once zoomed past the clustering threshold.
        let mut occupied = HashSet::<(i32, i32)>::new();
        let inv_cell = 1.0 / (1.5 * k).max(1.0);
        for poi_idx in visible {
            let p = &cat.pois[poi_idx];
            let [sx, sy] = to_screen(p.x, p.y);
            let key = ((sx * inv_cell).floor() as i32, (sy * inv_cell).floor() as i32);
            if !occupied.insert(key) {
                continue;
            }
            let rgb = cat.kinds[usize::from(p.kind_idx)].rgb;
            draw_pin_aa(dst_bgra, w, h, clip, sx, sy, r_pin, 1.3 * k, rgb);
            drawn_pins.push((poi_idx, sx, sy));
        }
    }

    // 4. Route line from Player -> Target (POI, Custom Pin, or Game Waypoint)
    let target_map = snap
        .selected_poi
        .and_then(|i| cat.pois.get(i).map(|p| [p.x, p.y]))
        .or(snap.custom_pin)
        .or(snap.waypoint);
    if let (Some(pl), Some(tmap)) = (snap.player, target_map) {
        let [pmx, pmy] = game_to_map(pl[0], pl[1]);
        draw_line(dst_bgra, w, h, clip, to_screen(pmx, pmy), to_screen(tmap[0], tmap[1]), [78, 240, 255], 165, true);
    }

    // 5. Game Waypoint marker (amber double ring)
    if let Some([wx, wy]) = snap.waypoint {
        let [sx, sy] = to_screen(wx, wy);
        ring_aa(dst_bgra, w, h, clip, sx, sy, 8.0 * k, 2.2 * k, [255, 194, 71], 0.95);
        fill_circle_aa(dst_bgra, w, h, clip, sx, sy, 3.2 * k, [255, 194, 71], 1.0);
    }

    // 6. Selected POI / Custom Pin highlight
    if let Some(poi_idx) = snap.selected_poi
        && let Some(p) = cat.pois.get(poi_idx)
    {
        let [sx, sy] = to_screen(p.x, p.y);
        let rgb = cat.kinds[usize::from(p.kind_idx)].rgb;
        ring_aa(dst_bgra, w, h, clip, sx, sy, 10.5 * k, 2.2 * k, [255, 255, 255], 0.95);
        ring_aa(dst_bgra, w, h, clip, sx, sy, 7.2 * k, 2.0 * k, [78, 240, 255], 1.0);
        fill_circle_aa(dst_bgra, w, h, clip, sx, sy, 5.2 * k, [12, 16, 26], 1.0);
        fill_circle_aa(dst_bgra, w, h, clip, sx, sy, 4.0 * k, rgb, 1.0);
        drawn_pins.push((poi_idx, sx, sy));
    } else if let Some([mx, my]) = snap.custom_pin {
        let [sx, sy] = to_screen(mx, my);
        ring_aa(dst_bgra, w, h, clip, sx, sy, 9.5 * k, 2.2 * k, [255, 92, 178], 0.95);
        fill_circle_aa(dst_bgra, w, h, clip, sx, sy, 3.8 * k, [255, 255, 255], 1.0);
    }

    // 7. Live Player GPS directional arrow
    if let Some(pl) = snap.player {
        let [pmx, pmy] = game_to_map(pl[0], pl[1]);
        let [sx, sy] = to_screen(pmx, pmy);
        draw_player_arrow(dst_bgra, w, h, clip, sx, sy, pl[3], k);
    }

    *LAST_METRICS.lock().unwrap_or_else(PoisonError::into_inner) = Some(ViewMetrics {
        canvas_rect: clip,
        output_at,
        k,
        center: snap.center,
        px_per_unit,
        drawn_pins,
        drawn_clusters,
    });
}

#[cfg(test)]
pub(crate) static TEST_GUARD: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coords_roundtrip_matches_vice_mapa() {
        let _g = TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        let [mx, my] = game_to_map(0.0, 0.0);
        assert!((mx - 512.0).abs() < 1e-4 && (my - 512.0).abs() < 1e-4);
        let [gx, gy] = map_to_game(mx, my);
        assert!(gx.abs() < 1e-3 && gy.abs() < 1e-3);
        let [mx2, my2] = game_to_map(1640.0, -920.0);
        let [gx2, gy2] = map_to_game(mx2, my2);
        assert!((gx2 - 1640.0).abs() < 1e-2 && (gy2 + 920.0).abs() < 1e-2);
    }

    #[test]
    fn embedded_poi_catalog_decompresses_and_filters() {
        let _g = TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        let cat = catalog();
        assert!(cat.pois.len() >= 10_500, "got {} pois", cat.pois.len());
        assert!(cat.kinds.len() >= 50, "got {} kinds", cat.kinds.len());
        assert!(cat.pois.iter().any(|p| p.kind_idx < cat.kinds.len() as u16 && !p.name_pt.is_empty()));
        apply_search("Vice Beach");
        assert!(rows().iter().any(|r| matches!(r, Row::Poi(_))));
        apply_search("");
    }

    #[test]
    fn embedded_day_and_night_jpegs_decode_and_rasterize() {
        let day = base_image(false).expect("day JPEG");
        let night = base_image(true).expect("night JPEG");
        assert_eq!((day.width, day.height), (2688, 2560));
        assert_eq!((night.width, night.height), (2688, 2560));
        let mut buf = vec![0u8; 320 * 240 * 4];
        let snap = snapshot();
        rasterize_into(&mut buf, 320, 240, [0, 0, 320, 240], (0, 0), 1.0, &snap);
        assert!(buf.chunks_exact(4).any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0));
    }

    #[test]
    fn web_url_uses_expected_vice_mapa_query_format() {
        let u = web_url();
        assert!(u.starts_with(WEB_BASE_URL));
        assert!(u.contains("view="));
    }

    #[test]
    fn screen_pin_drops_exact_custom_pin_away_from_drawn_dots_at_any_zoom() {
        let _g = TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        let cat = catalog();
        // Pick an existing dense POI and zoom in: 25px away from the POI must NOT snap to it
        // (regression check: previous `.clamp(14.0, 200.0)` floor forced 448m+ snapping at all zooms).
        let poi = &cat.pois[0];
        with_state(|st| {
            st.center = [poi.x, poi.y];
            st.zoom = 8.0;
            st.selected_poi = None;
            st.custom_pin = None;
        });
        let mut buf = vec![0u8; 1280 * 720 * 4];
        let snap = snapshot();
        rasterize_into(&mut buf, 1280, 720, [0, 0, 1280, 720], (0, 0), map_k_for_size(720), &snap);

        let k = map_k_for_size(720);
        let m = LAST_METRICS.lock().unwrap().as_ref().unwrap().clone();
        let (target_sx, target_sy) = (1..=6)
            .flat_map(|i| [(640.0 + (22.0 + i as f32 * 9.0) * k, 360.0 + 18.0 * k)])
            .find(|&(sx, sy)| !m.drawn_pins.iter().any(|&(_, px, py)| (px - sx).hypot(py - sy) <= 10.0 * k))
            .expect("empty spot near POI at 8x zoom");
        let expected = screen_to_map_coords(&snap, 1280, 720, k, target_sx, target_sy);
        let (is_poi, _) = select_or_pin_at_screen(target_sx, target_sy, 1280, 720, false);
        assert!(!is_poi, "click outside visible pin dot should drop exact custom pin, not snap to nearest POI");
        let after = snapshot();
        assert_eq!(after.selected_poi, None);
        let pin = after.custom_pin.expect("custom pin set");
        assert!((pin[0] - expected[0]).abs() < 1e-2 && (pin[1] - expected[1]).abs() < 1e-2);
    }

    #[test]
    fn overview_zoom_clusters_deterministically_without_overlapping_bubbles() {
        let _g = TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        with_state(|st| {
            st.center = DEFAULT_CENTER;
            st.zoom = 1.0;
            st.category_pick = 0;
            st.search.clear();
            rebuild_filter(st);
            st.selected_poi = None;
            st.custom_pin = None;
        });
        let k = map_k_for_size(1080);
        let mut buf = vec![0u8; 1920 * 1080 * 4];
        let snap = snapshot();
        rasterize_into(&mut buf, 1920, 1080, [0, 0, 1920, 1080], (0, 0), k, &snap);
        let first = LAST_METRICS.lock().unwrap().as_ref().unwrap().clone();
        assert!(!first.drawn_clusters.is_empty(), "zoomed-out atlas must produce cluster bubbles");
        assert!(first.drawn_clusters.iter().any(|c| c.count >= 25), "wider zoom-out clustering should yield substantial counts");
        assert!(first.drawn_pins.len() < 100, "unexpected flat pin flood at 1.0x: {}", first.drawn_pins.len());

        // Cluster bubbles must not collide or overlap with one another (zero Z-fighting).
        for (i, a) in first.drawn_clusters.iter().enumerate() {
            for b in &first.drawn_clusters[i + 1..] {
                let d = (a.sx - b.sx).hypot(a.sy - b.sy);
                assert!(
                    d >= a.r_px + b.r_px + 10.0 * k,
                    "clusters {} ({:?}) and {} ({:?}) overlap: d={d:.1} < {:.1}",
                    a.count,
                    [a.sx, a.sy],
                    b.count,
                    [b.sx, b.sy],
                    a.r_px + b.r_px + 10.0 * k
                );
            }
            for &(_, px, py) in &first.drawn_pins {
                let d = (a.sx - px).hypot(a.sy - py);
                assert!(
                    d >= a.r_px + 8.0 * k,
                    "pin at ({px:.1},{py:.1}) crowds cluster {} at ({:.1},{:.1}): d={d:.1}",
                    a.count,
                    a.sx,
                    a.sy
                );
            }
        }

        // Repeated repaints must yield identical bubble & pin ordering (zero flicker).
        for _ in 0..4 {
            rasterize_into(&mut buf, 1920, 1080, [0, 0, 1920, 1080], (0, 0), k, &snap);
            let again = LAST_METRICS.lock().unwrap().as_ref().unwrap().clone();
            assert_eq!(again.drawn_clusters.len(), first.drawn_clusters.len());
            for (a, b) in first.drawn_clusters.iter().zip(again.drawn_clusters.iter()) {
                assert_eq!(a.count, b.count);
                assert_eq!([a.sx, a.sy], [b.sx, b.sy]);
            }
            assert_eq!(again.drawn_pins, first.drawn_pins);
        }
    }

    #[test]
    fn zoomed_in_culls_by_spatial_grid_and_draws_viewport_pins_at_once() {
        let _g = TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        let cat = catalog();
        assert_eq!(cat.grid.len(), GRID_DIM * GRID_DIM);
        let poi = &cat.pois[0];
        with_state(|st| {
            st.center = [poi.x, poi.y];
            st.zoom = 5.0;
            st.category_pick = 0;
            st.search.clear();
            rebuild_filter(st);
            st.selected_poi = None;
        });
        let mut buf = vec![0u8; 1920 * 1080 * 4];
        let snap = snapshot();
        rasterize_into(&mut buf, 1920, 1080, [0, 0, 1920, 1080], (0, 0), map_k_for_size(1080), &snap);
        let m = LAST_METRICS.lock().unwrap().as_ref().unwrap().clone();
        assert!(m.drawn_clusters.is_empty(), "zoomed-in view should draw pins, not clusters");
        assert!(
            m.drawn_pins.len() > 200 && m.drawn_pins.len() < cat.pois.len() / 2,
            "expected full viewport POIs at once with spatial grid culling, got {} of {}",
            m.drawn_pins.len(),
            cat.pois.len()
        );
    }
}
