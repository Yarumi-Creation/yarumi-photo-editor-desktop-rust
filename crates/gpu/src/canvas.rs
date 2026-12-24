//! GPU compositor and canvas view.
//!
//! Layer tiles are uploaded once and kept in a texture cache keyed by tile id. For every visible canvas tile the
//! layers are blended by a compute shader, averaged down to the current zoom level and stored in a texture array;
//! drawing the view is then a single pass over that array. After an edit only the tiles that changed are redone.

use crate::Gpu;
use crate::view::{DisplayLut, LUT_SIZE, View};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wgpu::{BindingResource as Res, TextureFormat as Tf, TextureUsages as Use};
use yarumi_document::composite::{Op, plan};
use yarumi_document::layer::{Dirty, GradientShape, diff};
use yarumi_document::plane::PlaneTile;
use yarumi_document::tile::Pixels;
use yarumi_document::{Depth, Document, Layer, LayerKind, Mask, Plane, Rect, TILE, Tile, TileCoord};

const T: i32 = TILE as i32;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Compose {
    kind: u32,
    blend: u32,
    atop: u32,
    hdr: u32,
    opacity: f32,
    density: f32,
    outside: f32,
    adjust: u32,
    src_at: [i32; 2],
    origin: [i32; 2],
    src_bits: u32,
    mask_bits: u32,
    masked: u32,
    pad: u32,
    v: [f32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Reduce {
    at: [i32; 2],
    slot: i32,
    factor: i32,
    inside: [i32; 2],
    pad: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ViewUniform {
    mx: [f32; 2],
    my: [f32; 2],
    t: [f32; 2],
    size: [f32; 2],
    grid0: [i32; 2],
    grid: [i32; 2],
    level: i32,
    nearest: u32,
    flags: u32,
    phase: f32,
    background: [f32; 4],
    check_a: [f32; 4],
    check_b: [f32; 4],
    overlay: [f32; 4],
    sel_scale: [f32; 2],
    grid_step: f32,
    split: f32,
}

type Key = (u32, i32, i32);
struct Slot {
    key: Option<Key>,
    used: u64,
    /// Canvas tiles not yet drawn into this slot.
    stale: BTreeSet<TileCoord>,
}

struct Cached {
    view: wgpu::TextureView,
    bytes: u64,
    used: u64,
}

/// Counters for the diagnostics panel, all measured.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub tiles_composited: u32,
    pub dispatches: u32,
    pub uploads: u32,
    pub upload_bytes: u64,
    pub cache_bytes: u64,
    pub encode: Duration,
}

pub struct GpuCanvas {
    gpu: Gpu,
    compose: wgpu::ComputePipeline,
    compose_layout: wgpu::BindGroupLayout,
    reduce: wgpu::ComputePipeline,
    reduce_layout: wgpu::BindGroupLayout,
    view: wgpu::RenderPipeline,
    view_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    clear: wgpu::TextureView,
    no_table: wgpu::Buffer,
    lut: wgpu::Texture,
    lut_now: Option<DisplayLut>,
    selection: wgpu::Texture,
    /// Two buffers per nesting level of groups.
    stack: Vec<[wgpu::TextureView; 2]>,
    tiles: HashMap<u64, Cached>,
    tile_bytes: u64,
    /// Limit for cached layer tiles in bytes.
    pub vram_limit: u64,
    slots: Vec<Slot>,
    array: wgpu::Texture,
    doc: Option<Arc<Document>>,
    /// Adjustment settings by position in the plan.
    tables: Vec<Option<(u32, [f32; 16], wgpu::Buffer)>>,
    targets: Vec<wgpu::Texture>,
    frame: u64,
    pub stats: Stats,
    lost: Arc<AtomicBool>,
}

fn entry(binding: u32, vis: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty,
        count: None,
    }
}
fn buffer(ty: wgpu::BufferBindingType, dynamic: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: dynamic,
        min_binding_size: None,
    }
}
fn sampled(dim: wgpu::TextureViewDimension, filterable: bool) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable },
        view_dimension: dim,
        multisampled: false,
    }
}
fn storage(dim: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format: Tf::Rgba16Float,
        view_dimension: dim,
    }
}

fn texture(gpu: &Gpu, label: &str, size: [u32; 3], format: Tf, usage: Use, d3: bool) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: if d3 {
            wgpu::TextureDimension::D3
        } else {
            wgpu::TextureDimension::D2
        },
        format,
        usage,
        view_formats: &[],
    })
}
fn write(gpu: &Gpu, t: &wgpu::Texture, data: &[u8], row: u32, rows: u32) {
    gpu.queue.write_texture(
        t.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: Some(rows),
        },
        t.size(),
    );
}
fn array_view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

const SLOT_USAGE: Use = Use::TEXTURE_BINDING
    .union(Use::STORAGE_BINDING)
    .union(Use::COPY_SRC)
    .union(Use::COPY_DST);

impl GpuCanvas {
    pub fn new(gpu: Gpu) -> Self {
        let d = &gpu.device;
        let lost = Arc::new(AtomicBool::new(false));
        {
            let lost = lost.clone();
            d.set_device_lost_callback(move |reason, msg| {
                if !matches!(reason, wgpu::DeviceLostReason::Destroyed) {
                    tracing::error!("graphics device lost: {reason:?} {msg}");
                    lost.store(true, Ordering::Relaxed);
                }
            });
        }
        let (cs, fs) = (wgpu::ShaderStages::COMPUTE, wgpu::ShaderStages::FRAGMENT);
        use wgpu::{BufferBindingType as B, TextureViewDimension as D};
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let mut e = vec![entry(0, cs, buffer(B::Uniform, true))];
        e.extend((1..10).map(|i| entry(i, cs, sampled(D::D2, false))));
        e.push(entry(10, cs, buffer(B::Storage { read_only: true }, false)));
        e.push(entry(11, cs, storage(D::D2)));
        let compose_layout = layout("compose", &e);
        let reduce_layout = layout(
            "reduce",
            &[
                entry(0, cs, buffer(B::Uniform, true)),
                entry(1, cs, sampled(D::D2, false)),
                entry(2, cs, storage(D::D2Array)),
            ],
        );
        let view_layout = layout(
            "view",
            &[
                entry(0, fs, buffer(B::Uniform, false)),
                entry(1, fs, buffer(B::Storage { read_only: true }, false)),
                entry(2, fs, sampled(D::D2Array, false)),
                entry(3, fs, sampled(D::D3, true)),
                entry(4, fs, sampled(D::D2, true)),
                entry(5, fs, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        );
        let compute = |label, src: wgpu::ShaderModuleDescriptor, layout: &wgpu::BindGroupLayout, main| {
            d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: &[Some(layout)],
                    ..Default::default()
                })),
                module: &d.create_shader_module(src),
                entry_point: Some(main),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let compose = compute(
            "compose",
            wgpu::include_wgsl!("compose.wgsl"),
            &compose_layout,
            "compose",
        );
        let reduce = compute("reduce", wgpu::include_wgsl!("reduce.wgsl"), &reduce_layout, "reduce");
        let shader = d.create_shader_module(wgpu::include_wgsl!("view.wgsl"));
        let view = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("view"),
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("view"),
                bind_group_layouts: &[Some(&view_layout)],
                ..Default::default()
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(Tf::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let up = Use::TEXTURE_BINDING | Use::COPY_DST;
        let clear = texture(&gpu, "clear", [TILE as u32, TILE as u32, 1], Tf::Rgba8Unorm, up, false);
        write(&gpu, &clear, &vec![0; TILE * TILE * 4], TILE as u32 * 4, TILE as u32);
        let n = LUT_SIZE as u32;
        let lut = texture(&gpu, "display colours", [n, n, n], Tf::Rgba16Float, up, true);
        let selection = texture(&gpu, "selection", [1, 1, 1], Tf::R8Unorm, up, false);
        let array = texture(
            &gpu,
            "canvas tiles",
            [TILE as u32, TILE as u32, 1],
            Tf::Rgba16Float,
            SLOT_USAGE,
            false,
        );
        let no_table = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("no table"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Self {
            compose,
            compose_layout,
            reduce,
            reduce_layout,
            view,
            view_layout,
            sampler,
            clear: clear.create_view(&Default::default()),
            no_table,
            lut,
            lut_now: None,
            selection,
            stack: Vec::new(),
            tiles: HashMap::new(),
            tile_bytes: 0,
            vram_limit: 2 << 30,
            slots: vec![Slot {
                key: None,
                used: 0,
                stale: BTreeSet::new(),
            }],
            array,
            doc: None,
            tables: Vec::new(),
            targets: Vec::new(),
            frame: 0,
            stats: Stats::default(),
            lost,
            gpu,
        }
    }
    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    pub fn set_document(&mut self, doc: &Arc<Document>) {
        let old = self.doc.take();
        if old.as_ref().is_some_and(|o| Arc::ptr_eq(o, doc)) {
            self.doc = old;
            return;
        }
        match old.as_ref().map_or(Dirty::All, |o| diff(o, doc)) {
            Dirty::All => self.slots.iter_mut().for_each(|s| s.key = None),
            Dirty::Tiles(t) => {
                for s in &mut self.slots {
                    if let Some((l, x, y)) = s.key {
                        s.stale.extend(t.iter().filter(|c| (c.0 >> l, c.1 >> l) == (x, y)));
                    }
                }
            }
        }
        let same = |a: &Option<Plane>, b: &Option<Plane>| match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(&a.tiles, &b.tiles) && a.outside == b.outside,
            _ => false,
        };
        if !old.as_ref().is_some_and(|o| same(&o.selection, &doc.selection)) {
            self.upload_selection(doc);
        }
        self.tables = plan(&doc.layers)
            .iter()
            .map(|op| match op {
                Op::Draw {
                    layer:
                        Layer {
                            kind: LayerKind::Adjustment(a),
                            ..
                        },
                    ..
                } => {
                    let p = a.prepare();
                    let buf = if p.table.is_empty() {
                        self.no_table.clone()
                    } else {
                        let b = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("table"),
                            size: (p.table.len() * 16) as u64,
                            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.gpu.queue.write_buffer(&b, 0, bytemuck::cast_slice(&p.table));
                        b
                    };
                    Some((p.kind as u32, p.v, buf))
                }
                _ => None,
            })
            .collect();
        self.doc = Some(doc.clone());
    }

    fn upload_selection(&mut self, doc: &Document) {
        let Some(p) = &doc.selection else { return };
        // Very large canvases show the outline from a reduced copy.
        let max = self.gpu.device.limits().max_texture_dimension_2d.min(8192);
        let k = doc.width.max(doc.height).div_ceil(max);
        let (w, h) = (doc.width.div_ceil(k), doc.height.div_ceil(k));
        let mut data = vec![0u8; (w * h) as usize];
        {
            use rayon::prelude::*;
            data.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
                for (x, v) in row.iter_mut().enumerate() {
                    *v = (p.get(x as i32 * k as i32, y as i32 * k as i32) * 255.0) as u8;
                }
            });
        }
        self.selection = texture(
            &self.gpu,
            "selection",
            [w, h, 1],
            Tf::R8Unorm,
            Use::TEXTURE_BINDING | Use::COPY_DST,
            false,
        );
        write(&self.gpu, &self.selection, &data, w, h);
    }

    fn cached(&mut self, id: u64, make: impl FnOnce(&Gpu) -> (wgpu::Texture, u64)) -> wgpu::TextureView {
        let frame = self.frame;
        if let Some(c) = self.tiles.get_mut(&id) {
            c.used = frame;
            return c.view.clone();
        }
        let (t, bytes) = make(&self.gpu);
        self.stats.uploads += 1;
        self.stats.upload_bytes += bytes;
        self.tile_bytes += bytes;
        let view = t.create_view(&Default::default());
        self.tiles.insert(
            id,
            Cached {
                view: view.clone(),
                bytes,
                used: frame,
            },
        );
        view
    }
    fn tile_view(&mut self, t: &Tile) -> wgpu::TextureView {
        self.cached(t.id, |g| {
            let n = TILE as u32;
            let up = Use::TEXTURE_BINDING | Use::COPY_DST;
            let half = |px: Vec<[half::f16; 4]>| {
                // Display only: export composites on the CPU at full precision.
                let tex = texture(g, "layer tile", [n, n, 1], Tf::Rgba16Float, up, false);
                write(g, &tex, bytemuck::cast_slice(&px), n * 8, n);
                (tex, (TILE * TILE * 8) as u64)
            };
            match &t.pixels {
                Pixels::U8(p) => {
                    let tex = texture(g, "layer tile", [n, n, 1], Tf::Rgba8Unorm, up, false);
                    write(g, &tex, bytemuck::cast_slice(p), n * 4, n);
                    (tex, (TILE * TILE * 4) as u64)
                }
                Pixels::U16(p) => half(
                    p.iter()
                        .map(|p| p.map(|v| half::f16::from_f32(v as f32 / 65535.0)))
                        .collect(),
                ),
                Pixels::F32(p) => half(
                    p.iter()
                        .map(|p| p.map(|v| half::f16::from_f32(v.clamp(-65504.0, 65504.0))))
                        .collect(),
                ),
            }
        })
    }
    fn plane_view(&mut self, t: &PlaneTile) -> wgpu::TextureView {
        self.cached(t.id, |g| {
            let n = TILE as u32;
            let tex = texture(
                g,
                "mask tile",
                [n, n, 1],
                Tf::R16Float,
                Use::TEXTURE_BINDING | Use::COPY_DST,
                false,
            );
            let v: Vec<half::f16> = t
                .data
                .iter()
                .map(|&v| half::f16::from_f32(v as f32 / 65535.0))
                .collect();
            write(g, &tex, bytemuck::cast_slice(&v), n * 2, n);
            (tex, (TILE * TILE * 2) as u64)
        })
    }
    fn evict(&mut self) {
        if self.tile_bytes <= self.vram_limit {
            return;
        }
        let mut order: Vec<(u64, u64)> = self.tiles.iter().map(|(id, c)| (c.used, *id)).collect();
        order.sort_unstable();
        for (used, id) in order {
            if self.tile_bytes <= self.vram_limit * 3 / 4 || used == self.frame {
                break;
            }
            if let Some(c) = self.tiles.remove(&id) {
                self.tile_bytes -= c.bytes;
            }
        }
    }

    /// Make room for at least `n` display tiles.
    fn grow(&mut self, n: usize) -> bool {
        let max = self.gpu.device.limits().max_texture_array_layers as usize;
        if n <= self.slots.len() {
            return true;
        }
        if n > max {
            return false;
        }
        let size = (n * 3 / 2).min(max);
        let t = TILE as u32;
        self.array = texture(
            &self.gpu,
            "canvas tiles",
            [t, t, size as u32],
            Tf::Rgba16Float,
            SLOT_USAGE,
            false,
        );
        self.slots.clear();
        self.slots.resize_with(size, || Slot {
            key: None,
            used: 0,
            stale: BTreeSet::new(),
        });
        true
    }

    /// Draw the view into a texture the user interface can show. The flag says whether every visible tile is up to
    /// date; if not, call again soon.
    pub fn render(&mut self, v: &View, lut: &DisplayLut, budget: Option<Duration>) -> (wgpu::Texture, bool) {
        let start = Instant::now();
        self.frame += 1;
        self.stats = Stats::default();
        if self.lut_now.as_ref() != Some(lut) {
            let px: Vec<[half::f16; 4]> = lut
                .table
                .iter()
                .map(|c| [c[0], c[1], c[2], 1.0].map(half::f16::from_f32))
                .collect();
            let n = LUT_SIZE as u32;
            write(&self.gpu, &self.lut, bytemuck::cast_slice(&px), n * 8, n);
            self.lut_now = Some(lut.clone());
        }
        let doc = self.doc.clone();
        let (dw, dh) = doc.as_ref().map_or((0, 0), |d| (d.width, d.height));
        let vis = v.visible(dw, dh);
        let mut level = v.level();
        let range = |level: u32| {
            let s = T << level;
            if vis.is_empty() {
                Rect::new(0, 0, 0, 0)
            } else {
                Rect::new(vis.x0 / s, vis.y0 / s, (vis.x1 - 1) / s + 1, (vis.y1 - 1) / s + 1)
            }
        };
        let mut grid = range(level);
        while !self.grow((grid.width() * grid.height()) as usize) && level < 7 {
            level += 1;
            grid = range(level);
        }

        // Find or assign a cache slot for every visible tile, and collect what is missing.
        let mut table = vec![u32::MAX; ((grid.width() * grid.height()).max(1)) as usize];
        let mut by_key: HashMap<Key, usize> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.key.map(|k| (k, i)))
            .collect();
        let keys: Vec<Key> = (grid.y0..grid.y1)
            .flat_map(|y| (grid.x0..grid.x1).map(move |x| (level, x, y)))
            .collect();
        for k in &keys {
            if let Some(&i) = by_key.get(k) {
                self.slots[i].used = self.frame;
            }
        }
        let mut free: Vec<usize> = (0..self.slots.len())
            .filter(|&i| self.slots[i].used != self.frame || self.slots[i].key.is_none())
            .collect();
        free.sort_by_key(|&i| {
            std::cmp::Reverse(if self.slots[i].key.is_none() {
                0
            } else {
                self.slots[i].used + 1
            })
        });
        for &k in &keys {
            let i = *by_key.entry(k).or_insert_with(|| {
                let i = free.pop().unwrap_or(0);
                let (l, x, y) = k;
                let all = Rect::new(x * (T << l), y * (T << l), (x + 1) * (T << l), (y + 1) * (T << l));
                self.slots[i] = Slot {
                    key: Some(k),
                    used: self.frame,
                    stale: all.intersect(&Rect::new(0, 0, dw as i32, dh as i32)).tiles().collect(),
                };
                i
            });
            table[((k.2 - grid.y0) * grid.width() + (k.1 - grid.x0)) as usize] = i as u32;
        }

        let mut complete = true;
        if let Some(doc) = &doc {
            let work: Vec<(usize, TileCoord)> = table
                .iter()
                .filter_map(|&s| self.slots.get(s as usize).map(|slot| (s as usize, slot)))
                .flat_map(|(i, slot)| slot.stale.iter().map(move |&c| (i, c)))
                .collect();
            // A batch per submission bounds the uniform buffer and lets the card start early.
            for batch in work.chunks(32) {
                if budget.is_some_and(|b| start.elapsed() > b) {
                    complete = false;
                    break;
                }
                self.composite(doc, batch, level);
                for (s, c) in batch {
                    self.slots[*s].stale.remove(c);
                }
            }
        }
        self.evict();
        self.stats.cache_bytes = self.tile_bytes + (self.slots.len() * TILE * TILE * 8) as u64;

        let target = self.target(v.width.max(1), v.height.max(1));
        let (mx, my, t) = v.matrix();
        let sel = doc.as_ref().is_some_and(|d| d.selection.is_some());
        let k = [1.0 / dw.max(1) as f32, 1.0 / dh.max(1) as f32];
        let four = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
        let u = ViewUniform {
            mx,
            my,
            t,
            size: [dw as f32, dh as f32],
            grid0: [grid.x0, grid.y0],
            grid: [grid.width(), grid.height()],
            level: level as i32,
            nearest: v.nearest() as u32,
            flags: lut.linear_input as u32
                | (sel as u32) << 1
                | (v.clipping as u32) << 2
                | (v.grid.is_some() as u32) << 3
                | ((sel && v.quick_mask) as u32) << 4,
            phase: v.phase,
            background: four(v.background),
            check_a: four(v.checks[0]),
            check_b: four(v.checks[1]),
            overlay: v.overlay,
            sel_scale: k,
            grid_step: v.grid.unwrap_or(1.0),
            split: -1.0,
        };
        let d = &self.gpu.device;
        let buf = |data: &[u8], usage| {
            let b = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("view"),
                size: data.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.gpu.queue.write_buffer(&b, 0, data);
            b
        };
        let ub = buf(bytemuck::bytes_of(&u), wgpu::BufferUsages::UNIFORM);
        let sb = buf(bytemuck::cast_slice(&table), wgpu::BufferUsages::STORAGE);
        let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout: &self.view_layout,
            entries: &[
                bind(0, ub.as_entire_binding()),
                bind(1, sb.as_entire_binding()),
                bind(2, Res::TextureView(&array_view(&self.array))),
                bind(3, Res::TextureView(&self.lut.create_view(&Default::default()))),
                bind(4, Res::TextureView(&self.selection.create_view(&Default::default()))),
                bind(5, Res::Sampler(&self.sampler)),
            ],
        });
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.view);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.gpu.queue.submit([enc.finish()]);
        self.stats.encode = start.elapsed();
        (target, complete)
    }

    /// Alternate between textures so the one on screen is never being drawn to.
    fn target(&mut self, w: u32, h: u32) -> wgpu::Texture {
        self.targets.retain(|t| (t.width(), t.height()) == (w, h));
        if self.targets.len() < 3 {
            let usage = Use::RENDER_ATTACHMENT | Use::TEXTURE_BINDING | Use::COPY_SRC;
            self.targets.push(texture(
                &self.gpu,
                "canvas view",
                [w, h, 1],
                Tf::Rgba8Unorm,
                usage,
                false,
            ));
        }
        let t = if self.targets.len() < 3 {
            self.targets.len() - 1
        } else {
            0
        };
        let t = self.targets.remove(t);
        self.targets.push(t.clone());
        t
    }

    fn buffers(&mut self, level: usize) -> &[wgpu::TextureView; 2] {
        while self.stack.len() <= level {
            let make = || {
                let n = TILE as u32;
                let usage = Use::STORAGE_BINDING | Use::TEXTURE_BINDING;
                texture(&self.gpu, "blend buffer", [n, n, 1], Tf::Rgba16Float, usage, false)
                    .create_view(&Default::default())
            };
            let pair = [make(), make()];
            self.stack.push(pair);
        }
        &self.stack[level]
    }

    /// Blend all layers for each tile and store the reduced results in their slots.
    fn composite(&mut self, doc: &Arc<Document>, work: &[(usize, TileCoord)], level: u32) {
        let align = self.gpu.device.limits().min_uniform_buffer_offset_alignment.max(256) as usize;
        let mut uniforms: Vec<u8> = Vec::new();
        let mut push = |bytes: &[u8]| -> u32 {
            let at = uniforms.len();
            uniforms.extend_from_slice(bytes);
            uniforms.resize(uniforms.len().div_ceil(align) * align, 0);
            at as u32
        };
        enum Step {
            Compose {
                at: u32,
                views: Box<[wgpu::TextureView; 9]>,
                table: wgpu::Buffer,
                dst: wgpu::TextureView,
            },
            Reduce {
                at: u32,
                src: wgpu::TextureView,
            },
        }
        let mut steps: Vec<Step> = Vec::new();
        let ops = plan(&doc.layers);
        let clear = self.clear.clone();
        let hdr = (doc.depth == Depth::F32) as u32;
        for &(slot, c) in work {
            let origin = (c.0 * T, c.1 * T);
            // Per nesting level: which of the two buffers holds the result, `None` while still empty.
            let mut now: Vec<Option<usize>> = vec![None];
            for (i, op) in ops.iter().enumerate() {
                let (mut p, layer, mask, off): (Compose, Option<&Layer>, Option<&Mask>, (i32, i32)) = match op {
                    Op::Push => {
                        now.push(None);
                        continue;
                    }
                    Op::Pop {
                        blend,
                        opacity,
                        atop,
                        mask,
                    } => {
                        let p = Compose {
                            kind: 5,
                            blend: *blend as u32,
                            atop: *atop as u32,
                            opacity: *opacity,
                            ..Default::default()
                        };
                        (p, None, mask.map(|m| m.0), mask.map_or((0, 0), |m| m.1))
                    }
                    Op::Draw {
                        layer,
                        blend,
                        opacity,
                        atop,
                    } => {
                        let p = Compose {
                            blend: *blend as u32,
                            atop: *atop as u32,
                            opacity: *opacity,
                            ..Default::default()
                        };
                        (p, Some(layer), layer.active_mask(), layer.offset)
                    }
                };
                let mut group = None;
                if matches!(op, Op::Pop { .. }) {
                    let lvl = now.len() - 1;
                    group = now.pop().flatten().map(|k| self.buffers(lvl)[k].clone());
                    if group.is_none() {
                        continue; // nothing was drawn inside
                    }
                }
                let lvl = now.len() - 1;
                p.hdr = hdr;
                // Tile position in layer coordinates, and the 2x2 source tiles that cover it.
                let at = (origin.0 - off.0, origin.1 - off.1);
                let first = (at.0.div_euclid(T), at.1.div_euclid(T));
                p.src_at = [at.0.rem_euclid(T), at.1.rem_euclid(T)];
                p.origin = [at.0, at.1];
                let used = |i: usize| (i.is_multiple_of(2) || p.src_at[0] > 0) && (i / 2 == 0 || p.src_at[1] > 0);
                let near = |i: usize| (first.0 + (i % 2) as i32, first.1 + (i / 2) as i32);
                let mut views: [wgpu::TextureView; 9] = std::array::from_fn(|_| clear.clone());
                let mut table = self.no_table.clone();
                if let Some(l) = layer {
                    match &l.kind {
                        LayerKind::Raster(_) | LayerKind::Derived { .. } => {
                            let Some(t) = l.tiles() else { continue };
                            for i in (0..4).filter(|&i| used(i)) {
                                if let Some(t) = t.tiles.get(&near(i)) {
                                    views[1 + i] = self.tile_view(t);
                                    p.src_bits |= 1 << i;
                                }
                            }
                            if p.src_bits == 0 {
                                continue;
                            }
                        }
                        LayerKind::Fill(c) => {
                            p.kind = 1;
                            p.v[..4].copy_from_slice(c);
                        }
                        LayerKind::Gradient(g) => {
                            p.kind = if g.shape == GradientShape::Radial { 3 } else { 2 };
                            p.v[..4].copy_from_slice(&g.start);
                            p.v[4..8].copy_from_slice(&g.end);
                            p.v[8..10].copy_from_slice(&g.from);
                            p.v[10..12].copy_from_slice(&g.to);
                        }
                        LayerKind::Adjustment(_) => {
                            let Some(Some((kind, v, buf))) = self.tables.get(i) else {
                                continue;
                            };
                            (p.kind, p.adjust, p.v) = (4, *kind, *v);
                            table = buf.clone();
                            if now[lvl].is_none() {
                                continue; // nothing below to adjust
                            }
                        }
                        LayerKind::Group(_) => continue,
                    }
                }
                if let Some(g) = group {
                    views[1] = g;
                }
                if let Some(m) = mask {
                    p.masked = 1;
                    (p.density, p.outside) = (m.density, m.plane.outside as f32 / 65535.0);
                    for i in (0..4).filter(|&i| used(i)) {
                        if let Some(t) = m.plane.tiles.get(&near(i)) {
                            views[5 + i] = self.plane_view(t);
                            p.mask_bits |= 1 << i;
                        }
                    }
                    if p.mask_bits == 0 && m.effective(p.outside) <= 0.0 {
                        continue; // completely hidden here
                    }
                }
                let next = now[lvl].map_or(0, |k| 1 - k);
                if let Some(k) = now[lvl] {
                    views[0] = self.buffers(lvl)[k].clone();
                }
                let dst = self.buffers(lvl)[next].clone();
                now[lvl] = Some(next);
                steps.push(Step::Compose {
                    at: push(bytemuck::bytes_of(&p)),
                    views: Box::new(views),
                    table,
                    dst,
                });
            }
            let src = now[0].map_or_else(|| clear.clone(), |k| self.buffers(0)[k].clone());
            let f = 1i32 << level;
            let r = Reduce {
                at: [(c.0 & (f - 1)) * (T / f), (c.1 & (f - 1)) * (T / f)],
                slot: slot as i32,
                factor: f,
                inside: [
                    (doc.width as i32 - origin.0).clamp(0, T),
                    (doc.height as i32 - origin.1).clamp(0, T),
                ],
                pad: [0; 2],
            };
            steps.push(Step::Reduce {
                at: push(bytemuck::bytes_of(&r)),
                src,
            });
            self.stats.tiles_composited += 1;
        }

        let d = &self.gpu.device;
        let ub = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compose"),
            size: uniforms.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.gpu.queue.write_buffer(&ub, 0, &uniforms);
        let uniform = |size: usize| {
            Res::Buffer(wgpu::BufferBinding {
                buffer: &ub,
                offset: 0,
                size: wgpu::BufferSize::new(size as u64),
            })
        };
        let array = array_view(&self.array);
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            for s in &steps {
                self.stats.dispatches += 1;
                match s {
                    Step::Compose { at, views, table, dst } => {
                        let mut e = vec![bind(0, uniform(size_of::<Compose>()))];
                        e.extend(views.iter().zip(1..).map(|(v, i)| bind(i, Res::TextureView(v))));
                        e.push(bind(10, table.as_entire_binding()));
                        e.push(bind(11, Res::TextureView(dst)));
                        let g = d.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("compose"),
                            layout: &self.compose_layout,
                            entries: &e,
                        });
                        pass.set_pipeline(&self.compose);
                        pass.set_bind_group(0, &g, &[*at]);
                        pass.dispatch_workgroups(TILE as u32 / 8, TILE as u32 / 8, 1);
                    }
                    Step::Reduce { at, src } => {
                        let g = d.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("reduce"),
                            layout: &self.reduce_layout,
                            entries: &[
                                bind(0, uniform(size_of::<Reduce>())),
                                bind(1, Res::TextureView(src)),
                                bind(2, Res::TextureView(&array)),
                            ],
                        });
                        pass.set_pipeline(&self.reduce);
                        pass.set_bind_group(0, &g, &[*at]);
                        let n = (TILE as u32 >> level).div_ceil(8);
                        pass.dispatch_workgroups(n, n, 1);
                    }
                }
            }
        }
        self.gpu.queue.submit([enc.finish()]);
    }

    /// Copy a rendered view back to memory (tests, screenshots).
    pub fn read(&self, t: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (t.width(), t.height());
        let row = (w * 4).div_ceil(256) * 256;
        let d = &self.gpu.device;
        let b = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &b,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            t.size(),
        );
        self.gpu.queue.submit([enc.finish()]);
        b.map_async(wgpu::MapMode::Read, .., |_| {});
        let _ = d.poll(wgpu::PollType::wait_indefinitely());
        let Ok(m) = b.get_mapped_range(..) else {
            return Vec::new();
        };
        m.chunks(row as usize)
            .flat_map(|r| r[..w as usize * 4].iter().copied())
            .collect()
    }

    /// Ids of everything cached, for tests of reuse.
    pub fn cached_tiles(&self) -> HashSet<u64> {
        self.tiles.keys().copied().collect()
    }
}

fn bind(binding: u32, resource: Res) -> wgpu::BindGroupEntry {
    wgpu::BindGroupEntry { binding, resource }
}
