//! Hand-written D3D11 and DXGI declarations.
//!
//! ADR-0001 forbids third-party crates including binding-only ones, so every
//! entry point and every vtable is transcribed here against the SDK headers.
//! These are *declarations*: nothing in this module does anything except
//! describe an ABI.
//!
//! # Every slot is named, including the unused ones
//!
//! A vtable struct lists **all** of its interface's methods in order, not only
//! the ones this crate calls. Unused slots are [`Slot`] — a raw pointer of the
//! same size — named for the method they stand for.
//!
//! This is the crate's most important convention, because of how getting it
//! wrong behaves. It is not a compile error and usually not a null
//! dereference: it is calling whatever function sits at the index you meant
//! with the arguments of the one you intended, which crashes on a good day and
//! returns plausible nonsense on a bad one. Writing the whole table means the
//! only thing that must be right is the *order*, which is checkable by reading
//! down the header. **Nothing anywhere computes a slot index**, so filling in
//! an unused slot later is a type change in place and can never shift anything.
//!
//! Design: `docs/architecture/render-d3d11.md`

#![allow(non_snake_case, non_camel_case_types)]

use crate::com::{GUID, HRESULT, IUnknown, IUnknownVtbl, Interface};
use std::ffi::c_void;

/// A vtable slot this crate does not call.
///
/// Present so the table has the right length and every later slot the right
/// index. Same size as any function pointer.
pub type Slot = *const c_void;

/// A Windows boolean: zero is false.
pub type BOOL = i32;

// ---------------------------------------------------------------------------
// Enumerations and flags
// ---------------------------------------------------------------------------

/// `D3D_DRIVER_TYPE_UNKNOWN`: the adapter passed in decides.
///
/// Required — not merely permitted — when `pAdapter` is not null. Passing an
/// adapter *and* a driver type is `E_INVALIDARG`, which is how this project
/// selects a card: name one, and say nothing about its type.
pub const D3D_DRIVER_TYPE_UNKNOWN: u32 = 0;
/// `D3D_DRIVER_TYPE_HARDWARE`: the display adapter.
pub const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
/// `D3D_DRIVER_TYPE_WARP`: the high-performance software rasterizer.
///
/// The fallback when a machine has no usable GPU — a headless server, a remote
/// session, a VM. It is still D3D11 and still exercises every line of this
/// crate, which is why a machine without a GPU tests the plumbing rather than
/// skipping it.
pub const D3D_DRIVER_TYPE_WARP: u32 = 5;

/// `D3D_FEATURE_LEVEL_11_0`, the level ADR-0004 targets.
pub const D3D_FEATURE_LEVEL_11_0: u32 = 0xb000;
/// `D3D_FEATURE_LEVEL_11_1`.
pub const D3D_FEATURE_LEVEL_11_1: u32 = 0xb100;

/// `D3D11_SDK_VERSION`. A constant the runtime checks; not a version to bump.
pub const D3D11_SDK_VERSION: u32 = 7;

/// `DXGI_USAGE_RENDER_TARGET_OUTPUT`.
pub const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;

/// `DXGI_SWAP_EFFECT_DISCARD`: the blt model, supported everywhere.
pub const DXGI_SWAP_EFFECT_DISCARD: u32 = 0;
/// `DXGI_SWAP_EFFECT_FLIP_DISCARD`: the flip model ADR-0004 asks for.
///
/// Tear-free and cheaper than blt, and Windows 10 or later. Needs at least two
/// buffers and a back buffer with one sample — this backend renders to its own
/// multisampled target and resolves into the swapchain, so that costs nothing.
pub const DXGI_SWAP_EFFECT_FLIP_DISCARD: u32 = 4;

/// `D3D11_CREATE_DEVICE_BGRA_SUPPORT`.
pub const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;
/// `D3D11_CREATE_DEVICE_DEBUG`, which needs the graphics tools installed.
pub const D3D11_CREATE_DEVICE_DEBUG: u32 = 0x2;

/// `DXGI_FORMAT_R8G8B8A8_UNORM`: the canvas's own byte order.
pub const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
/// `DXGI_FORMAT_B8G8R8A8_UNORM`: what a window wants (see `stage_platform`).
pub const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;

/// `D3D11_USAGE_DEFAULT`: GPU read and write.
pub const D3D11_USAGE_DEFAULT: u32 = 0;
/// `D3D11_USAGE_STAGING`: for getting pixels back to the CPU.
pub const D3D11_USAGE_STAGING: u32 = 3;
/// `D3D11_USAGE_DYNAMIC`: written by the CPU every frame, read by the GPU.
pub const D3D11_USAGE_DYNAMIC: u32 = 2;

/// `D3D11_BIND_RENDER_TARGET`.
pub const D3D11_BIND_RENDER_TARGET: u32 = 0x20;

/// `D3D11_BIND_SHADER_RESOURCE`.
pub const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;

/// `D3D11_SRV_DIMENSION_TEXTURE2D`.
pub const D3D11_SRV_DIMENSION_TEXTURE2D: u32 = 4;

/// `D3D11_FILTER_MIN_MAG_MIP_LINEAR`: bilinear within a level.
///
/// Bilinear rather than trilinear in effect, because a texture is uploaded with
/// exactly one level: the level is chosen on the CPU by the *software*
/// renderer's own rule, so that both backends sample the same pixels.
pub const D3D11_FILTER_MIN_MAG_MIP_LINEAR: u32 = 0x15;

/// `D3D11_TEXTURE_ADDRESS_CLAMP`, which is what `sample_level` does off the
/// edge.
pub const D3D11_TEXTURE_ADDRESS_CLAMP: u32 = 3;

/// `D3D11_FLOAT32_MAX`, the sampler's default upper LOD clamp.
pub const D3D11_FLOAT32_MAX: f32 = 3.402_823_4e38;

/// `D3D11_CPU_ACCESS_READ`.
pub const D3D11_CPU_ACCESS_READ: u32 = 0x2_0000;
/// `D3D11_CPU_ACCESS_WRITE`.
pub const D3D11_CPU_ACCESS_WRITE: u32 = 0x1_0000;

/// `D3D11_MAP_READ`.
pub const D3D11_MAP_READ: u32 = 1;
/// `D3D11_MAP_WRITE`: for a staging texture, which is never renamed.
pub const D3D11_MAP_WRITE: u32 = 2;
/// `D3D11_MAP_WRITE_DISCARD`: the driver hands back fresh storage rather than
/// waiting for the last frame's draws to finish reading the old.
pub const D3D11_MAP_WRITE_DISCARD: u32 = 4;
/// `D3D11_MAP_WRITE_NO_OVERWRITE`: the caller promises not to touch anything
/// a draw already queued may read, so the driver hands back the same storage.
pub const D3D11_MAP_WRITE_NO_OVERWRITE: u32 = 5;

/// `D3D11_RTV_DIMENSION_TEXTURE2D`.
///
/// 4, from the header: `UNKNOWN` 0, `BUFFER` 1, `TEXTURE1D` 2,
/// `TEXTURE1DARRAY` 3, `TEXTURE2D` 4. This was transcribed as 3 for a long
/// time and nothing noticed, because every render-target view in this crate is
/// created with a null descriptor and the constant was never read. The first
/// descriptor written against the old value would have asked for a 1D array
/// view of a 2D texture, and the driver would have said `E_INVALIDARG` with no
/// hint as to which field.
pub const D3D11_RTV_DIMENSION_TEXTURE2D: u32 = 4;

/// `DXGI_FORMAT_R32G32_FLOAT`, a vertex position.
pub const DXGI_FORMAT_R32G32_FLOAT: u32 = 16;
/// `DXGI_FORMAT_R32G32B32A32_FLOAT`, a vertex colour.
pub const DXGI_FORMAT_R32G32B32A32_FLOAT: u32 = 2;

/// `D3D11_INPUT_PER_VERTEX_DATA`.
pub const D3D11_INPUT_PER_VERTEX_DATA: u32 = 0;

/// `D3D11_BIND_VERTEX_BUFFER`.
pub const D3D11_BIND_VERTEX_BUFFER: u32 = 0x1;

/// `D3D11_USAGE_IMMUTABLE`: contents given at creation and never changed.
pub const D3D11_USAGE_IMMUTABLE: u32 = 1;

/// `D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST`.
pub const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;

/// `DXGI_FORMAT_D24_UNORM_S8_UINT`: 24 bits of depth this backend never uses,
/// and the 8 bits of stencil it fills paths with.
pub const DXGI_FORMAT_D24_UNORM_S8_UINT: u32 = 45;

/// `D3D11_BIND_DEPTH_STENCIL`.
pub const D3D11_BIND_DEPTH_STENCIL: u32 = 0x40;

/// `D3D11_DSV_DIMENSION_TEXTURE2D`.
pub const D3D11_DSV_DIMENSION_TEXTURE2D: u32 = 3;

/// `D3D11_CLEAR_STENCIL`.
pub const D3D11_CLEAR_STENCIL: u32 = 0x2;
/// `D3D11_CLEAR_DEPTH`.
pub const D3D11_CLEAR_DEPTH: u32 = 0x1;

/// `D3D11_DEPTH_WRITE_MASK_ALL`.
pub const D3D11_DEPTH_WRITE_MASK_ALL: u32 = 1;

/// `D3D11_COMPARISON_EQUAL`.
pub const D3D11_COMPARISON_EQUAL: u32 = 3;

/// Sample counts to ask for, best first.
///
/// More samples means finer coverage: with `n` samples an edge pixel can only
/// take one of `n + 1` coverage values, against the software renderer's exact
/// area. 16 is the most D3D11 defines, 4 is the least every device must
/// support, and 8 is what most desktop hardware actually offers.
pub const SAMPLE_COUNTS: [u32; 3] = [16, 8, 4];

/// `D3D11_DEPTH_WRITE_MASK_ZERO`: depth is never written here.
pub const D3D11_DEPTH_WRITE_MASK_ZERO: u32 = 0;

/// `D3D11_COMPARISON_NEVER`.
pub const D3D11_COMPARISON_NEVER: u32 = 1;
/// `D3D11_COMPARISON_NOT_EQUAL`.
pub const D3D11_COMPARISON_NOT_EQUAL: u32 = 6;
/// `D3D11_COMPARISON_ALWAYS`.
pub const D3D11_COMPARISON_ALWAYS: u32 = 8;

/// `D3D11_STENCIL_OP_KEEP`.
pub const D3D11_STENCIL_OP_KEEP: u32 = 1;
/// `D3D11_STENCIL_OP_ZERO`.
pub const D3D11_STENCIL_OP_ZERO: u32 = 2;
/// `D3D11_STENCIL_OP_INCR_SAT`: one more, stopping at 255 rather than wrapping.
///
/// For a count that only ever goes up -- a stroke's stamps, which are a union
/// and all wound one way. Wrapping there is a hole wherever exactly 256 of
/// them overlap; see `Pipeline::stencil_union`.
pub const D3D11_STENCIL_OP_INCR_SAT: u32 = 4;
/// `D3D11_STENCIL_OP_INVERT`, which is the even-odd rule in one operation.
pub const D3D11_STENCIL_OP_INVERT: u32 = 6;
/// `D3D11_STENCIL_OP_INCR`, wrapping rather than saturating.
///
/// Wrapping is the correct one for a winding count: `INCR_SAT` would stick at
/// 255 and never come back down, so a path wound 256 times would fill wrongly.
/// Nothing real winds that far, and picking the saturating one anyway would be
/// choosing a bug that never fires for no reason.
pub const D3D11_STENCIL_OP_INCR: u32 = 7;
/// `D3D11_STENCIL_OP_DECR`, wrapping.
pub const D3D11_STENCIL_OP_DECR: u32 = 8;

/// `D3D11_BLEND_ZERO`.
pub const D3D11_BLEND_ZERO: u32 = 1;
/// `D3D11_BLEND_ONE`.
pub const D3D11_BLEND_ONE: u32 = 2;
/// `D3D11_BLEND_SRC_ALPHA`.
pub const D3D11_BLEND_SRC_ALPHA: u32 = 5;
/// `D3D11_BLEND_INV_SRC_ALPHA`.
pub const D3D11_BLEND_INV_SRC_ALPHA: u32 = 6;
/// `D3D11_BLEND_OP_ADD`.
pub const D3D11_BLEND_OP_ADD: u32 = 1;
/// `D3D11_COLOR_WRITE_ENABLE_ALL`.
pub const D3D11_COLOR_WRITE_ENABLE_ALL: u8 = 15;

/// `D3D11_FILL_SOLID`.
pub const D3D11_FILL_SOLID: u32 = 3;
/// `D3D11_CULL_NONE`.
///
/// Chosen rather than defaulted. The default rasterizer state culls back faces,
/// so a triangle whose winding a caller did not think about disappears -- and
/// 2D geometry has no meaningful facing to think about.
pub const D3D11_CULL_NONE: u32 = 1;

// ---------------------------------------------------------------------------
// Structures
// ---------------------------------------------------------------------------

/// `DXGI_SAMPLE_DESC`. One sample, quality zero, means no multisampling.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DXGI_SAMPLE_DESC {
    /// Samples per pixel.
    pub Count: u32,
    /// Vendor-defined quality tier.
    pub Quality: u32,
}

/// `D3D11_TEXTURE2D_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_TEXTURE2D_DESC {
    /// Width in texels.
    pub Width: u32,
    /// Height in texels.
    pub Height: u32,
    /// Mip levels; zero means a full chain.
    pub MipLevels: u32,
    /// Array slices.
    pub ArraySize: u32,
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// Multisampling.
    pub SampleDesc: DXGI_SAMPLE_DESC,
    /// One of the `D3D11_USAGE_*` constants.
    pub Usage: u32,
    /// `D3D11_BIND_*` flags.
    pub BindFlags: u32,
    /// `D3D11_CPU_ACCESS_*` flags.
    pub CPUAccessFlags: u32,
    /// `D3D11_RESOURCE_MISC_*` flags.
    pub MiscFlags: u32,
}

/// `D3D11_SUBRESOURCE_DATA`, for a texture created with initial contents.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_SUBRESOURCE_DATA {
    /// The pixels.
    pub pSysMem: *const c_void,
    /// Bytes per row.
    pub SysMemPitch: u32,
    /// Bytes per depth slice.
    pub SysMemSlicePitch: u32,
}

/// `D3D11_RENDER_TARGET_VIEW_DESC`.
///
/// The header's union of per-dimension members is a three-word tail here, which
/// is enough for the `Texture2D { MipSlice }` case and is the only case this
/// crate creates. A larger member of that union — `Texture2DArray` is three
/// words — would need the tail widened before it could be used.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_RENDER_TARGET_VIEW_DESC {
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// One of the `D3D11_RTV_DIMENSION_*` constants.
    pub ViewDimension: u32,
    /// The union tail: `MipSlice` first.
    pub union: [u32; 3],
}

/// `D3D11_MAPPED_SUBRESOURCE`, what `Map` fills in.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_MAPPED_SUBRESOURCE {
    /// The mapped memory.
    pub pData: *mut c_void,
    /// Bytes per row, which is **not** width times bytes per pixel: the driver
    /// picks its own alignment and a reader that assumes otherwise gets a
    /// sheared image.
    pub RowPitch: u32,
    /// Bytes per depth slice.
    pub DepthPitch: u32,
}

/// `D3D11_VIEWPORT`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_VIEWPORT {
    /// Left edge in pixels.
    pub TopLeftX: f32,
    /// Top edge in pixels.
    pub TopLeftY: f32,
    /// Width in pixels.
    pub Width: f32,
    /// Height in pixels.
    pub Height: f32,
    /// Near depth, normally 0.
    pub MinDepth: f32,
    /// Far depth, normally 1.
    pub MaxDepth: f32,
}

/// `DXGI_RATIONAL`. Zero over one means "whatever the output is doing".
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DXGI_RATIONAL {
    /// Top.
    pub Numerator: u32,
    /// Bottom.
    pub Denominator: u32,
}

/// `DXGI_MODE_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DXGI_MODE_DESC {
    /// Width in pixels.
    pub Width: u32,
    /// Height in pixels.
    pub Height: u32,
    /// Refresh rate; zeroes leave it to the output.
    pub RefreshRate: DXGI_RATIONAL,
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// Scanline ordering; zero is unspecified.
    pub ScanlineOrdering: u32,
    /// Scaling; zero is unspecified.
    pub Scaling: u32,
}

/// `DXGI_SWAP_CHAIN_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DXGI_SWAP_CHAIN_DESC {
    /// The back buffer's size and format.
    pub BufferDesc: DXGI_MODE_DESC,
    /// Multisampling on the *back buffer*, which the flip model requires to be
    /// one sample.
    pub SampleDesc: DXGI_SAMPLE_DESC,
    /// `DXGI_USAGE_*` flags.
    pub BufferUsage: u32,
    /// How many back buffers.
    pub BufferCount: u32,
    /// The window to present to.
    pub OutputWindow: *mut c_void,
    /// Whether to start windowed. Always true here: full screen is a
    /// presentation decision, and a borderless window covering the display is
    /// the shape a projector wants anyway.
    pub Windowed: BOOL,
    /// One of the `DXGI_SWAP_EFFECT_*` constants.
    pub SwapEffect: u32,
    /// `DXGI_SWAP_CHAIN_FLAG_*`.
    pub Flags: u32,
}

/// `D3D11_BUFFER_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_BUFFER_DESC {
    /// Size in bytes.
    pub ByteWidth: u32,
    /// One of the `D3D11_USAGE_*` constants.
    pub Usage: u32,
    /// `D3D11_BIND_*` flags.
    pub BindFlags: u32,
    /// `D3D11_CPU_ACCESS_*` flags.
    pub CPUAccessFlags: u32,
    /// `D3D11_RESOURCE_MISC_*` flags.
    pub MiscFlags: u32,
    /// Stride for a structured buffer; zero otherwise.
    pub StructureByteStride: u32,
}

/// `D3D11_INPUT_ELEMENT_DESC`: one field of a vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_INPUT_ELEMENT_DESC {
    /// The HLSL semantic, as a null-terminated C string that must outlive the
    /// `CreateInputLayout` call.
    pub SemanticName: *const u8,
    /// The semantic index, for `TEXCOORD0`, `TEXCOORD1` and so on.
    pub SemanticIndex: u32,
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// Which vertex buffer slot this field comes from.
    pub InputSlot: u32,
    /// Byte offset within the vertex.
    pub AlignedByteOffset: u32,
    /// Per-vertex or per-instance.
    pub InputSlotClass: u32,
    /// Instancing step rate; zero for per-vertex data.
    pub InstanceDataStepRate: u32,
}

/// `D3D11_DEPTH_STENCIL_VIEW_DESC`.
///
/// The header union of per-dimension members is a three-word tail, as in
/// [`D3D11_RENDER_TARGET_VIEW_DESC`]; `Texture2D { MipSlice }` is the only case
/// this crate creates.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_DEPTH_STENCIL_VIEW_DESC {
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// One of the `D3D11_DSV_DIMENSION_*` constants.
    pub ViewDimension: u32,
    /// `D3D11_DSV_*` flags; zero for a writable view.
    pub Flags: u32,
    /// The union tail: `MipSlice` first.
    pub union: [u32; 3],
}

/// `D3D11_DEPTH_STENCILOP_DESC`: what to do to the stencil for one facing.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_DEPTH_STENCILOP_DESC {
    /// When the stencil test fails.
    pub StencilFailOp: u32,
    /// When the stencil test passes and the depth test fails.
    pub StencilDepthFailOp: u32,
    /// When both pass.
    pub StencilPassOp: u32,
    /// How the stencil value is compared against the reference.
    pub StencilFunc: u32,
}

/// `D3D11_DEPTH_STENCIL_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_DEPTH_STENCIL_DESC {
    /// Whether the depth test runs at all.
    pub DepthEnable: BOOL,
    /// One of the `D3D11_DEPTH_WRITE_MASK_*` constants.
    pub DepthWriteMask: u32,
    /// How depth is compared.
    pub DepthFunc: u32,
    /// Whether the stencil test runs.
    pub StencilEnable: BOOL,
    /// Which bits are read.
    pub StencilReadMask: u8,
    /// Which bits are written.
    pub StencilWriteMask: u8,
    /// Operations for front-facing triangles.
    pub FrontFace: D3D11_DEPTH_STENCILOP_DESC,
    /// Operations for back-facing triangles.
    pub BackFace: D3D11_DEPTH_STENCILOP_DESC,
}

/// `D3D11_RENDER_TARGET_BLEND_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_RENDER_TARGET_BLEND_DESC {
    /// Whether blending happens.
    pub BlendEnable: BOOL,
    /// Source colour factor.
    pub SrcBlend: u32,
    /// Destination colour factor.
    pub DestBlend: u32,
    /// How the two are combined.
    pub BlendOp: u32,
    /// Source alpha factor.
    pub SrcBlendAlpha: u32,
    /// Destination alpha factor.
    pub DestBlendAlpha: u32,
    /// How the two alphas are combined.
    pub BlendOpAlpha: u32,
    /// Which channels are written; zero writes none, which is how the stencil
    /// pass draws geometry without touching the picture.
    pub RenderTargetWriteMask: u8,
}

/// `D3D11_BLEND_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_BLEND_DESC {
    /// Whether alpha-to-coverage is used.
    pub AlphaToCoverageEnable: BOOL,
    /// Whether each render target blends independently.
    pub IndependentBlendEnable: BOOL,
    /// Per-target blending; only the first is read unless the flag above is set.
    pub RenderTarget: [D3D11_RENDER_TARGET_BLEND_DESC; 8],
}

/// `D3D11_SHADER_RESOURCE_VIEW_DESC`.
///
/// The header union is a four-word tail here; `Texture2D { MostDetailedMip,
/// MipLevels }` uses the first two.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_SHADER_RESOURCE_VIEW_DESC {
    /// One of the `DXGI_FORMAT_*` constants.
    pub Format: u32,
    /// One of the `D3D11_SRV_DIMENSION_*` constants.
    pub ViewDimension: u32,
    /// The union tail.
    pub union: [u32; 4],
}

/// `D3D11_SAMPLER_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_SAMPLER_DESC {
    /// One of the `D3D11_FILTER_*` constants.
    pub Filter: u32,
    /// Addressing outside 0..1 horizontally.
    pub AddressU: u32,
    /// Vertically.
    pub AddressV: u32,
    /// In depth.
    pub AddressW: u32,
    /// Level-of-detail bias.
    pub MipLODBias: f32,
    /// Anisotropy, used only by the anisotropic filters.
    pub MaxAnisotropy: u32,
    /// Comparison function, for comparison filters.
    pub ComparisonFunc: u32,
    /// The colour `BORDER` addressing returns.
    pub BorderColor: [f32; 4],
    /// Lower level-of-detail clamp.
    pub MinLOD: f32,
    /// Upper level-of-detail clamp.
    pub MaxLOD: f32,
}

/// `D3D11_RASTERIZER_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_RASTERIZER_DESC {
    /// One of the `D3D11_FILL_*` constants.
    pub FillMode: u32,
    /// One of the `D3D11_CULL_*` constants.
    pub CullMode: u32,
    /// Whether counter-clockwise triangles face forward.
    pub FrontCounterClockwise: BOOL,
    /// Constant depth offset.
    pub DepthBias: i32,
    /// Maximum depth offset.
    pub DepthBiasClamp: f32,
    /// Slope-scaled depth offset.
    pub SlopeScaledDepthBias: f32,
    /// Whether to clip against the depth range.
    pub DepthClipEnable: BOOL,
    /// Whether the scissor rectangle applies.
    pub ScissorEnable: BOOL,
    /// Whether to use the multisample rasterization rules.
    pub MultisampleEnable: BOOL,
    /// Whether to antialias lines.
    pub AntialiasedLineEnable: BOOL,
}

// ---------------------------------------------------------------------------
// ID3D11Device
// ---------------------------------------------------------------------------

/// `ID3D11Device`.
#[repr(C)]
pub struct ID3D11Device {
    /// The method table.
    pub vtable: *const ID3D11DeviceVtbl,
}

// SAFETY: `#[repr(C)]` with a single vtable pointer, and `ID3D11DeviceVtbl`
// begins with `IUnknownVtbl`'s three slots.
unsafe impl Interface for ID3D11Device {}

/// `ID3D11Device`'s 43 slots, in header order.
///
/// `GetFeatureLevel` is slot 38 and is the self-test ADR-0004 asks for,
/// precisely because it is deep: a table that is short, or misordered anywhere
/// above it, hands back the wrong function.
#[repr(C)]
pub struct ID3D11DeviceVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IUnknown::AddRef`.
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `IUnknown::Release`.
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `CreateBuffer`. Slot 4.
    pub CreateBuffer: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_BUFFER_DESC,
        *const D3D11_SUBRESOURCE_DATA,
        *mut *mut ID3D11Buffer,
    ) -> HRESULT,
    /// `CreateTexture1D`.
    pub CreateTexture1D: Slot,
    /// `CreateTexture2D`.
    pub CreateTexture2D: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_TEXTURE2D_DESC,
        *const D3D11_SUBRESOURCE_DATA,
        *mut *mut ID3D11Texture2D,
    ) -> HRESULT,
    /// `CreateTexture3D`.
    pub CreateTexture3D: Slot,
    /// `CreateShaderResourceView`. Slot 8.
    pub CreateShaderResourceView: unsafe extern "system" fn(
        *mut ID3D11Device,
        *mut ID3D11Resource,
        *const D3D11_SHADER_RESOURCE_VIEW_DESC,
        *mut *mut ID3D11ShaderResourceView,
    ) -> HRESULT,
    /// `CreateUnorderedAccessView`.
    pub CreateUnorderedAccessView: Slot,
    /// `CreateRenderTargetView`.
    pub CreateRenderTargetView: unsafe extern "system" fn(
        *mut ID3D11Device,
        *mut ID3D11Resource,
        *const D3D11_RENDER_TARGET_VIEW_DESC,
        *mut *mut ID3D11RenderTargetView,
    ) -> HRESULT,
    /// `CreateDepthStencilView`. Slot 11.
    pub CreateDepthStencilView: unsafe extern "system" fn(
        *mut ID3D11Device,
        *mut ID3D11Resource,
        *const D3D11_DEPTH_STENCIL_VIEW_DESC,
        *mut *mut ID3D11DepthStencilView,
    ) -> HRESULT,
    /// `CreateInputLayout`. Slot 12.
    pub CreateInputLayout: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_INPUT_ELEMENT_DESC,
        u32,
        *const c_void,
        usize,
        *mut *mut ID3D11InputLayout,
    ) -> HRESULT,
    /// `CreateVertexShader`. Slot 13.
    pub CreateVertexShader: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const c_void,
        usize,
        *mut c_void,
        *mut *mut ID3D11VertexShader,
    ) -> HRESULT,
    /// `CreateGeometryShader`.
    pub CreateGeometryShader: Slot,
    /// `CreateGeometryShaderWithStreamOutput`.
    pub CreateGeometryShaderWithStreamOutput: Slot,
    /// `CreatePixelShader`. Slot 16.
    pub CreatePixelShader: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const c_void,
        usize,
        *mut c_void,
        *mut *mut ID3D11PixelShader,
    ) -> HRESULT,
    /// `CreateHullShader`.
    pub CreateHullShader: Slot,
    /// `CreateDomainShader`.
    pub CreateDomainShader: Slot,
    /// `CreateComputeShader`.
    pub CreateComputeShader: Slot,
    /// `CreateClassLinkage`.
    pub CreateClassLinkage: Slot,
    /// `CreateBlendState`. Slot 21.
    pub CreateBlendState: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_BLEND_DESC,
        *mut *mut ID3D11BlendState,
    ) -> HRESULT,
    /// `CreateDepthStencilState`. Slot 22.
    pub CreateDepthStencilState: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_DEPTH_STENCIL_DESC,
        *mut *mut ID3D11DepthStencilState,
    ) -> HRESULT,
    /// `CreateRasterizerState`. Slot 23.
    pub CreateRasterizerState: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_RASTERIZER_DESC,
        *mut *mut ID3D11RasterizerState,
    ) -> HRESULT,
    /// `CreateSamplerState`. Slot 24.
    pub CreateSamplerState: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_SAMPLER_DESC,
        *mut *mut ID3D11SamplerState,
    ) -> HRESULT,
    /// `CreateQuery`. Slot 25.
    pub CreateQuery: unsafe extern "system" fn(
        *mut ID3D11Device,
        *const D3D11_QUERY_DESC,
        *mut *mut ID3D11Query,
    ) -> HRESULT,
    /// `CreatePredicate`.
    pub CreatePredicate: Slot,
    /// `CreateCounter`.
    pub CreateCounter: Slot,
    /// `CreateDeferredContext`.
    pub CreateDeferredContext: Slot,
    /// `OpenSharedResource`.
    pub OpenSharedResource: Slot,
    /// `CheckFormatSupport`.
    pub CheckFormatSupport: Slot,
    /// `CheckMultisampleQualityLevels`. Slot 31.
    pub CheckMultisampleQualityLevels:
        unsafe extern "system" fn(*mut ID3D11Device, u32, u32, *mut u32) -> HRESULT,
    /// `CheckCounterInfo`.
    pub CheckCounterInfo: Slot,
    /// `CheckCounter`.
    pub CheckCounter: Slot,
    /// `CheckFeatureSupport`.
    pub CheckFeatureSupport: Slot,
    /// `GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `GetFeatureLevel`. Slot 38, and the vtable self-test.
    pub GetFeatureLevel: unsafe extern "system" fn(*mut ID3D11Device) -> u32,
    /// `GetCreationFlags`.
    pub GetCreationFlags: Slot,
    /// `GetDeviceRemovedReason`.
    pub GetDeviceRemovedReason: Slot,
    /// `GetImmediateContext`.
    pub GetImmediateContext:
        unsafe extern "system" fn(*mut ID3D11Device, *mut *mut ID3D11DeviceContext),
    /// `SetExceptionMode`.
    pub SetExceptionMode: Slot,
    /// `GetExceptionMode`.
    pub GetExceptionMode: Slot,
}

// ---------------------------------------------------------------------------
// ID3D11DeviceContext
// ---------------------------------------------------------------------------

/// `ID3D11DeviceContext`.
#[repr(C)]
pub struct ID3D11DeviceContext {
    /// The method table.
    pub vtable: *const ID3D11DeviceContextVtbl,
}

// SAFETY: `#[repr(C)]` with a single vtable pointer, and the vtable begins with
// `IUnknownVtbl`'s three slots.
unsafe impl Interface for ID3D11DeviceContext {}

/// `ID3D11DeviceContext`'s 115 slots, in header order.
///
/// Inherits `ID3D11DeviceChild`, which is why slots 4 to 7 are `GetDevice` and
/// the private-data trio before anything about drawing appears.
#[repr(C)]
pub struct ID3D11DeviceContextVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IUnknown::AddRef`.
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `IUnknown::Release`.
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `ID3D11DeviceChild::GetDevice`.
    pub GetDevice: unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut *mut ID3D11Device),
    /// `ID3D11DeviceChild::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `ID3D11DeviceChild::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `ID3D11DeviceChild::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `VSSetConstantBuffers`.
    pub VSSetConstantBuffers: Slot,
    /// `PSSetShaderResources`. Slot 9.
    pub PSSetShaderResources: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        u32,
        u32,
        *const *mut ID3D11ShaderResourceView,
    ),
    /// `PSSetShader`. Slot 10.
    pub PSSetShader: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11PixelShader,
        *const *mut c_void,
        u32,
    ),
    /// `PSSetSamplers`. Slot 11.
    pub PSSetSamplers: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        u32,
        u32,
        *const *mut ID3D11SamplerState,
    ),
    /// `VSSetShader`. Slot 12.
    pub VSSetShader: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11VertexShader,
        *const *mut c_void,
        u32,
    ),
    /// `DrawIndexed`.
    pub DrawIndexed: Slot,
    /// `Draw`. Slot 14.
    pub Draw: unsafe extern "system" fn(*mut ID3D11DeviceContext, u32, u32),
    /// `Map`. Slot 15.
    pub Map: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11Resource,
        u32,
        u32,
        u32,
        *mut D3D11_MAPPED_SUBRESOURCE,
    ) -> HRESULT,
    /// `Unmap`. Slot 16.
    pub Unmap: unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11Resource, u32),
    /// `PSSetConstantBuffers`.
    pub PSSetConstantBuffers: Slot,
    /// `IASetInputLayout`. Slot 18.
    pub IASetInputLayout:
        unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11InputLayout),
    /// `IASetVertexBuffers`. Slot 19.
    pub IASetVertexBuffers: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        u32,
        u32,
        *const *mut ID3D11Buffer,
        *const u32,
        *const u32,
    ),
    /// `IASetIndexBuffer`.
    pub IASetIndexBuffer: Slot,
    /// `DrawIndexedInstanced`.
    pub DrawIndexedInstanced: Slot,
    /// `DrawInstanced`.
    pub DrawInstanced: Slot,
    /// `GSSetConstantBuffers`.
    pub GSSetConstantBuffers: Slot,
    /// `GSSetShader`.
    pub GSSetShader: Slot,
    /// `IASetPrimitiveTopology`. Slot 25.
    pub IASetPrimitiveTopology: unsafe extern "system" fn(*mut ID3D11DeviceContext, u32),
    /// `VSSetShaderResources`.
    pub VSSetShaderResources: Slot,
    /// `VSSetSamplers`.
    pub VSSetSamplers: Slot,
    /// `Begin`.
    pub Begin: unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11Asynchronous),
    /// `End`.
    pub End: unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11Asynchronous),
    /// `GetData`. Slot 29.
    ///
    /// Returns `S_FALSE` — success, but not an error — while the GPU has not
    /// reached the query yet. A caller must loop on that rather than treat it
    /// as failure, which is why `check` tests the sign of an `HRESULT` and not
    /// whether it is zero.
    pub GetData: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11Asynchronous,
        *mut core::ffi::c_void,
        u32,
        u32,
    ) -> HRESULT,
    /// `SetPredication`.
    pub SetPredication: Slot,
    /// `GSSetShaderResources`.
    pub GSSetShaderResources: Slot,
    /// `GSSetSamplers`.
    pub GSSetSamplers: Slot,
    /// `OMSetRenderTargets`. Slot 34.
    pub OMSetRenderTargets: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        u32,
        *const *mut ID3D11RenderTargetView,
        *mut ID3D11DepthStencilView,
    ),
    /// `OMSetRenderTargetsAndUnorderedAccessViews`.
    pub OMSetRenderTargetsAndUnorderedAccessViews: Slot,
    /// `OMSetBlendState`. Slot 36.
    pub OMSetBlendState: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11BlendState,
        *const [f32; 4],
        u32,
    ),
    /// `OMSetDepthStencilState`. Slot 37.
    pub OMSetDepthStencilState:
        unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11DepthStencilState, u32),
    /// `SOSetTargets`.
    pub SOSetTargets: Slot,
    /// `DrawAuto`.
    pub DrawAuto: Slot,
    /// `DrawIndexedInstancedIndirect`.
    pub DrawIndexedInstancedIndirect: Slot,
    /// `DrawInstancedIndirect`.
    pub DrawInstancedIndirect: Slot,
    /// `Dispatch`.
    pub Dispatch: Slot,
    /// `DispatchIndirect`.
    pub DispatchIndirect: Slot,
    /// `RSSetState`. Slot 44.
    pub RSSetState: unsafe extern "system" fn(*mut ID3D11DeviceContext, *mut ID3D11RasterizerState),
    /// `RSSetViewports`. Slot 45.
    pub RSSetViewports:
        unsafe extern "system" fn(*mut ID3D11DeviceContext, u32, *const D3D11_VIEWPORT),
    /// `RSSetScissorRects`.
    pub RSSetScissorRects: Slot,
    /// `CopySubresourceRegion`.
    pub CopySubresourceRegion: Slot,
    /// `CopyResource`. Slot 48.
    pub CopyResource: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11Resource,
        *mut ID3D11Resource,
    ),
    /// `UpdateSubresource`.
    pub UpdateSubresource: Slot,
    /// `CopyStructureCount`.
    pub CopyStructureCount: Slot,
    /// `ClearRenderTargetView`. Slot 51.
    pub ClearRenderTargetView: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11RenderTargetView,
        *const [f32; 4],
    ),
    /// `ClearUnorderedAccessViewUint`.
    pub ClearUnorderedAccessViewUint: Slot,
    /// `ClearUnorderedAccessViewFloat`.
    pub ClearUnorderedAccessViewFloat: Slot,
    /// `ClearDepthStencilView`. Slot 54.
    pub ClearDepthStencilView: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11DepthStencilView,
        u32,
        f32,
        u8,
    ),
    /// `GenerateMips`.
    pub GenerateMips: Slot,
    /// `SetResourceMinLOD`.
    pub SetResourceMinLOD: Slot,
    /// `GetResourceMinLOD`.
    pub GetResourceMinLOD: Slot,
    /// `ResolveSubresource`. Slot 58.
    ///
    /// Averages a multisampled surface down to a single-sample one, which is
    /// what turns per-sample coverage into an antialiased pixel.
    pub ResolveSubresource: unsafe extern "system" fn(
        *mut ID3D11DeviceContext,
        *mut ID3D11Resource,
        u32,
        *mut ID3D11Resource,
        u32,
        u32,
    ),
    /// `ExecuteCommandList`.
    pub ExecuteCommandList: Slot,
    /// `HSSetShaderResources`.
    pub HSSetShaderResources: Slot,
    /// `HSSetShader`.
    pub HSSetShader: Slot,
    /// `HSSetSamplers`.
    pub HSSetSamplers: Slot,
    /// `HSSetConstantBuffers`.
    pub HSSetConstantBuffers: Slot,
    /// `DSSetShaderResources`.
    pub DSSetShaderResources: Slot,
    /// `DSSetShader`.
    pub DSSetShader: Slot,
    /// `DSSetSamplers`.
    pub DSSetSamplers: Slot,
    /// `DSSetConstantBuffers`.
    pub DSSetConstantBuffers: Slot,
    /// `CSSetShaderResources`.
    pub CSSetShaderResources: Slot,
    /// `CSSetUnorderedAccessViews`.
    pub CSSetUnorderedAccessViews: Slot,
    /// `CSSetShader`.
    pub CSSetShader: Slot,
    /// `CSSetSamplers`.
    pub CSSetSamplers: Slot,
    /// `CSSetConstantBuffers`.
    pub CSSetConstantBuffers: Slot,
    /// `VSGetConstantBuffers`.
    pub VSGetConstantBuffers: Slot,
    /// `PSGetShaderResources`.
    pub PSGetShaderResources: Slot,
    /// `PSGetShader`.
    pub PSGetShader: Slot,
    /// `PSGetSamplers`.
    pub PSGetSamplers: Slot,
    /// `VSGetShader`.
    pub VSGetShader: Slot,
    /// `PSGetConstantBuffers`.
    pub PSGetConstantBuffers: Slot,
    /// `IAGetInputLayout`.
    pub IAGetInputLayout: Slot,
    /// `IAGetVertexBuffers`.
    pub IAGetVertexBuffers: Slot,
    /// `IAGetIndexBuffer`.
    pub IAGetIndexBuffer: Slot,
    /// `GSGetConstantBuffers`.
    pub GSGetConstantBuffers: Slot,
    /// `GSGetShader`.
    pub GSGetShader: Slot,
    /// `IAGetPrimitiveTopology`.
    pub IAGetPrimitiveTopology: Slot,
    /// `VSGetShaderResources`.
    pub VSGetShaderResources: Slot,
    /// `VSGetSamplers`.
    pub VSGetSamplers: Slot,
    /// `GetPredication`.
    pub GetPredication: Slot,
    /// `GSGetShaderResources`.
    pub GSGetShaderResources: Slot,
    /// `GSGetSamplers`.
    pub GSGetSamplers: Slot,
    /// `OMGetRenderTargets`.
    pub OMGetRenderTargets: Slot,
    /// `OMGetRenderTargetsAndUnorderedAccessViews`.
    pub OMGetRenderTargetsAndUnorderedAccessViews: Slot,
    /// `OMGetBlendState`.
    pub OMGetBlendState: Slot,
    /// `OMGetDepthStencilState`.
    pub OMGetDepthStencilState: Slot,
    /// `SOGetTargets`.
    pub SOGetTargets: Slot,
    /// `RSGetState`.
    pub RSGetState: Slot,
    /// `RSGetViewports`.
    pub RSGetViewports: Slot,
    /// `RSGetScissorRects`.
    pub RSGetScissorRects: Slot,
    /// `HSGetShaderResources`.
    pub HSGetShaderResources: Slot,
    /// `HSGetShader`.
    pub HSGetShader: Slot,
    /// `HSGetSamplers`.
    pub HSGetSamplers: Slot,
    /// `HSGetConstantBuffers`.
    pub HSGetConstantBuffers: Slot,
    /// `DSGetShaderResources`.
    pub DSGetShaderResources: Slot,
    /// `DSGetShader`.
    pub DSGetShader: Slot,
    /// `DSGetSamplers`.
    pub DSGetSamplers: Slot,
    /// `DSGetConstantBuffers`.
    pub DSGetConstantBuffers: Slot,
    /// `CSGetShaderResources`.
    pub CSGetShaderResources: Slot,
    /// `CSGetUnorderedAccessViews`.
    pub CSGetUnorderedAccessViews: Slot,
    /// `CSGetShader`.
    pub CSGetShader: Slot,
    /// `CSGetSamplers`.
    pub CSGetSamplers: Slot,
    /// `CSGetConstantBuffers`.
    pub CSGetConstantBuffers: Slot,
    /// `ClearState`.
    pub ClearState: Slot,
    /// `Flush`. Slot 112.
    pub Flush: unsafe extern "system" fn(*mut ID3D11DeviceContext),
    /// `GetType`.
    pub GetType: Slot,
    /// `GetContextFlags`.
    pub GetContextFlags: Slot,
    /// `FinishCommandList`.
    pub FinishCommandList: Slot,
}

// ---------------------------------------------------------------------------
// Resources and views
// ---------------------------------------------------------------------------

/// `ID3D11Resource`, the base of every texture and buffer.
///
/// Only ever held and passed along, never called through beyond `Release`, so
/// its vtable is declared as `IUnknown`'s — which is the prefix of the real one
/// and is all this crate needs. Calling anything else through this would be
/// reading past what is declared, so nothing does.
#[repr(C)]
pub struct ID3D11Resource {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: `#[repr(C)]` with a single vtable pointer whose table is declared as
// `IUnknownVtbl`, which every COM vtable begins with.
unsafe impl Interface for ID3D11Resource {}

/// `ID3D11Texture2D`. Held and passed as a resource; see [`ID3D11Resource`].
#[repr(C)]
pub struct ID3D11Texture2D {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11Texture2D {}

impl ID3D11Texture2D {
    /// The same object seen as the resource it is.
    ///
    /// A cast rather than a `QueryInterface`, which is correct for a C++
    /// single-inheritance COM interface: `ID3D11Texture2D` *is* an
    /// `ID3D11Resource`, so the pointer is already right and no reference is
    /// being taken.
    pub fn as_resource(ptr: *mut Self) -> *mut ID3D11Resource {
        ptr.cast::<ID3D11Resource>()
    }
}

/// `ID3D11RenderTargetView`. Held and passed; see [`ID3D11Resource`].
#[repr(C)]
pub struct ID3D11RenderTargetView {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11RenderTargetView {}

// ---------------------------------------------------------------------------
// Pipeline objects
//
// All held and passed, never called through beyond `Release`, so each declares
// `IUnknown`'s table -- which is the prefix of its real one. See
// [`ID3D11Resource`] for why that is enough and what it forbids.
// ---------------------------------------------------------------------------

/// `ID3D11Buffer`.
#[repr(C)]
pub struct ID3D11Buffer {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11Buffer {}

/// `ID3D11InputLayout`.
#[repr(C)]
pub struct ID3D11InputLayout {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11InputLayout {}

/// `ID3D11VertexShader`.
#[repr(C)]
pub struct ID3D11VertexShader {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11VertexShader {}

/// `ID3D11PixelShader`.
#[repr(C)]
pub struct ID3D11PixelShader {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11PixelShader {}

/// `ID3D11RasterizerState`.
#[repr(C)]
pub struct ID3D11RasterizerState {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11RasterizerState {}

/// `ID3D11DepthStencilView`.
#[repr(C)]
pub struct ID3D11DepthStencilView {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11DepthStencilView {}

/// `IDXGIDevice`. An `ID3D11Device` is also one of these.
///
/// The way to the adapter, and the only reason this crate asks an object for a
/// second interface at all.
#[repr(C)]
pub struct IDXGIDevice {
    /// The method table.
    pub vtable: *const IDXGIDeviceVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIDevice {}

/// `IID_IDXGIDevice`, `{54ec77fa-1377-44e6-8c32-88fd5f44c84c}`.
pub const IID_IDXGIDEVICE: GUID = GUID {
    data1: 0x54ec_77fa,
    data2: 0x1377,
    data3: 0x44e6,
    data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
};

/// `IDXGIDevice`'s method table.
///
/// Inherits `IDXGIObject`, which inherits `IUnknown`.
#[repr(C)]
pub struct IDXGIDeviceVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `GetAdapter`. Slot 7.
    pub GetAdapter: unsafe extern "system" fn(*mut IDXGIDevice, *mut *mut IDXGIAdapter) -> HRESULT,
    /// `CreateSurface`.
    pub CreateSurface: Slot,
    /// `QueryResourceResidency`.
    pub QueryResourceResidency: Slot,
    /// `SetGPUThreadPriority`.
    pub SetGPUThreadPriority: Slot,
    /// `GetGPUThreadPriority`.
    pub GetGPUThreadPriority: Slot,
}

/// `IDXGIDevice1`: an `IDXGIDevice` that can be told how many frames may wait
/// to be shown. Every DXGI 1.1 device is one.
#[repr(C)]
pub struct IDXGIDevice1 {
    /// The method table.
    pub vtable: *const IDXGIDevice1Vtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIDevice1 {}

/// `IID_IDXGIDevice1`, `{77db970f-6276-48ba-ba28-070143b4392c}`.
pub const IID_IDXGIDEVICE1: GUID = GUID {
    data1: 0x77db_970f,
    data2: 0x6276,
    data3: 0x48ba,
    data4: [0xba, 0x28, 0x07, 0x01, 0x43, 0xb4, 0x39, 0x2c],
};

/// `IDXGIDevice1`'s method table: `IDXGIDevice`'s twelve, then two of its own.
#[repr(C)]
pub struct IDXGIDevice1Vtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `IDXGIDevice::GetAdapter`.
    pub GetAdapter: Slot,
    /// `IDXGIDevice::CreateSurface`.
    pub CreateSurface: Slot,
    /// `IDXGIDevice::QueryResourceResidency`.
    pub QueryResourceResidency: Slot,
    /// `IDXGIDevice::SetGPUThreadPriority`.
    pub SetGPUThreadPriority: Slot,
    /// `IDXGIDevice::GetGPUThreadPriority`.
    pub GetGPUThreadPriority: Slot,
    /// `SetMaximumFrameLatency`. Slot 12.
    pub SetMaximumFrameLatency: unsafe extern "system" fn(*mut IDXGIDevice1, u32) -> HRESULT,
    /// `GetMaximumFrameLatency`. Slot 13.
    pub GetMaximumFrameLatency: unsafe extern "system" fn(*mut IDXGIDevice1, *mut u32) -> HRESULT,
}

/// `IDXGIAdapter`. The card, as DXGI describes it.
#[repr(C)]
pub struct IDXGIAdapter {
    /// The method table.
    pub vtable: *const IDXGIAdapterVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIAdapter {}

/// `IDXGIAdapter`'s method table.
#[repr(C)]
pub struct IDXGIAdapterVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `EnumOutputs`.
    pub EnumOutputs: Slot,
    /// `GetDesc`. Slot 8.
    pub GetDesc: unsafe extern "system" fn(*mut IDXGIAdapter, *mut DXGI_ADAPTER_DESC) -> HRESULT,
    /// `CheckInterfaceSupport`.
    pub CheckInterfaceSupport: Slot,
}

/// `DXGI_ADAPTER_DESC`.
///
/// `Description` is 128 UTF-16 code units, which is why this is 304 bytes and
/// not obviously so. Only the memory fields are read here; the rest is declared
/// because the driver fills the whole thing and a short struct would be a short
/// write into somebody else's stack.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC {
    /// The adapter's name, NUL-terminated UTF-16.
    pub Description: [u16; 128],
    /// PCI vendor identifier.
    pub VendorId: u32,
    /// PCI device identifier.
    pub DeviceId: u32,
    /// PCI subsystem identifier.
    pub SubSysId: u32,
    /// PCI revision.
    pub Revision: u32,
    /// Bytes of memory on the card itself, not shared with the system.
    pub DedicatedVideoMemory: usize,
    /// Bytes of system memory reserved for the card at boot.
    pub DedicatedSystemMemory: usize,
    /// Bytes of system memory the card may share.
    pub SharedSystemMemory: usize,
    /// The adapter's locally unique identifier.
    pub AdapterLuid: [u32; 2],
}

impl Default for DXGI_ADAPTER_DESC {
    fn default() -> Self {
        Self {
            Description: [0; 128],
            VendorId: 0,
            DeviceId: 0,
            SubSysId: 0,
            Revision: 0,
            DedicatedVideoMemory: 0,
            DedicatedSystemMemory: 0,
            SharedSystemMemory: 0,
            AdapterLuid: [0; 2],
        }
    }
}

/// `IDXGIOutput`. One display an adapter drives.
///
/// Wanted for exactly one field: `DXGI_OUTPUT_DESC::Monitor`, the `HMONITOR`
/// the window system uses for the same display. It is what lets the adapter
/// policy answer "which card drives the display this *window* is on?" rather
/// than "which card drives a display?" -- and those differ on a desktop with
/// a headset on one card and the monitor on the other.
#[repr(C)]
pub struct IDXGIOutput {
    /// The method table.
    pub vtable: *const IDXGIOutputVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIOutput {}

/// `IDXGIOutput`'s method table: `IUnknown`'s three, `IDXGIObject`'s four,
/// then twelve of its own, of which `GetDesc` is the only one called.
#[repr(C)]
pub struct IDXGIOutputVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `GetDesc`. Slot 7.
    pub GetDesc: unsafe extern "system" fn(*mut IDXGIOutput, *mut DXGI_OUTPUT_DESC) -> HRESULT,
    /// `GetDisplayModeList`.
    pub GetDisplayModeList: Slot,
    /// `FindClosestMatchingMode`.
    pub FindClosestMatchingMode: Slot,
    /// `WaitForVBlank`.
    pub WaitForVBlank: Slot,
    /// `TakeOwnership`.
    pub TakeOwnership: Slot,
    /// `ReleaseOwnership`.
    pub ReleaseOwnership: Slot,
    /// `GetGammaControlCapabilities`.
    pub GetGammaControlCapabilities: Slot,
    /// `SetGammaControl`.
    pub SetGammaControl: Slot,
    /// `GetGammaControl`.
    pub GetGammaControl: Slot,
    /// `SetDisplaySurface`.
    pub SetDisplaySurface: Slot,
    /// `GetDisplaySurfaceData`.
    pub GetDisplaySurfaceData: Slot,
    /// `GetFrameStatistics`.
    pub GetFrameStatistics: Slot,
}

/// `DXGI_OUTPUT_DESC`.
///
/// 96 bytes: a 32-unit UTF-16 name, a `RECT`, two 32-bit fields, and the
/// monitor handle at 88, which is what the size assertion below pins. The
/// `RECT` is spelled as four `i32`s so this crate does not reach into
/// `stage_platform::sys` for a type the driver only fills.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_OUTPUT_DESC {
    /// The display's device name, `\\.\DISPLAY1` and so on, NUL-terminated.
    pub DeviceName: [u16; 32],
    /// Where on the desktop it is: left, top, right, bottom.
    pub DesktopCoordinates: [i32; 4],
    /// Whether it is part of the desktop at all.
    pub AttachedToDesktop: i32,
    /// `DXGI_MODE_ROTATION`.
    pub Rotation: u32,
    /// The `HMONITOR` the window system knows this display by.
    pub Monitor: *mut c_void,
}

impl Default for DXGI_OUTPUT_DESC {
    fn default() -> Self {
        Self {
            DeviceName: [0; 32],
            DesktopCoordinates: [0; 4],
            AttachedToDesktop: 0,
            Rotation: 0,
            Monitor: std::ptr::null_mut(),
        }
    }
}

/// `IDXGIAdapter1`. An `IDXGIAdapter` that can also describe itself with flags.
///
/// Wanted for exactly one field: `DXGI_ADAPTER_DESC1::Flags` says whether an
/// adapter is a *software* one. Without it, the only way to recognise the
/// Microsoft Basic Render Driver is to match its PCI vendor and device
/// identifiers, which is a magic number standing in for a fact the API states.
#[repr(C)]
pub struct IDXGIAdapter1 {
    /// The method table.
    pub vtable: *const IDXGIAdapter1Vtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIAdapter1 {}

/// `IDXGIAdapter1`'s method table: `IDXGIAdapter`'s ten, then `GetDesc1`.
#[repr(C)]
pub struct IDXGIAdapter1Vtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `IDXGIAdapter::EnumOutputs`. Slot 7.
    ///
    /// One [`IDXGIOutput`] per display the adapter drives, in order;
    /// `DXGI_ERROR_NOT_FOUND` past the last one.
    pub EnumOutputs:
        unsafe extern "system" fn(*mut IDXGIAdapter1, u32, *mut *mut IDXGIOutput) -> HRESULT,
    /// `IDXGIAdapter::GetDesc`.
    pub GetDesc: Slot,
    /// `IDXGIAdapter::CheckInterfaceSupport`.
    pub CheckInterfaceSupport: Slot,
    /// `GetDesc1`. Slot 10.
    pub GetDesc1: unsafe extern "system" fn(*mut IDXGIAdapter1, *mut DXGI_ADAPTER_DESC1) -> HRESULT,
}

/// `DXGI_ADAPTER_DESC1`. `DXGI_ADAPTER_DESC` with a `Flags` field after it.
///
/// 312 bytes rather than 304: the extra `u32` is padded out to the struct's
/// eight-byte alignment, which is the kind of thing the size assertion below
/// exists to catch.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC1 {
    /// The adapter's name, NUL-terminated UTF-16.
    pub Description: [u16; 128],
    /// PCI vendor identifier.
    pub VendorId: u32,
    /// PCI device identifier.
    pub DeviceId: u32,
    /// PCI subsystem identifier.
    pub SubSysId: u32,
    /// PCI revision.
    pub Revision: u32,
    /// Bytes of memory on the card itself, not shared with the system.
    pub DedicatedVideoMemory: usize,
    /// Bytes of system memory reserved for the card at boot.
    pub DedicatedSystemMemory: usize,
    /// Bytes of system memory the card may share.
    pub SharedSystemMemory: usize,
    /// The adapter's locally unique identifier.
    pub AdapterLuid: [u32; 2],
    /// `DXGI_ADAPTER_FLAG`. See [`DXGI_ADAPTER_FLAG_SOFTWARE`].
    pub Flags: u32,
}

impl Default for DXGI_ADAPTER_DESC1 {
    fn default() -> Self {
        Self {
            Description: [0; 128],
            VendorId: 0,
            DeviceId: 0,
            SubSysId: 0,
            Revision: 0,
            DedicatedVideoMemory: 0,
            DedicatedSystemMemory: 0,
            SharedSystemMemory: 0,
            AdapterLuid: [0; 2],
            Flags: 0,
        }
    }
}

/// `DXGI_ADAPTER_FLAG_SOFTWARE`. The adapter is a software rasterizer.
///
/// The Microsoft Basic Render Driver carries this, and it is the reason
/// enumeration is done through `EnumAdapters1` rather than `EnumAdapters`:
/// a machine's adapter list contains something that is not a card, and picking
/// the card requires being able to say so.
pub const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

/// `IID_IDXGIAdapter1`, `{29038f61-3839-4626-91fd-086879011a05}`.
pub const IID_IDXGIADAPTER1: GUID = GUID {
    data1: 0x2903_8f61,
    data2: 0x3839,
    data3: 0x4626,
    data4: [0x91, 0xfd, 0x08, 0x68, 0x79, 0x01, 0x1a, 0x05],
};

/// `IDXGIFactory1`. The list of adapters on the machine.
#[repr(C)]
pub struct IDXGIFactory1 {
    /// The method table.
    pub vtable: *const IDXGIFactory1Vtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIFactory1 {}

/// `IDXGIFactory1`'s 14 slots, in header order.
///
/// Inherits `IDXGIFactory`, which inherits `IDXGIObject`, which inherits
/// `IUnknown` — hence three, then four, then five, then two.
#[repr(C)]
pub struct IDXGIFactory1Vtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `IDXGIFactory::EnumAdapters`.
    pub EnumAdapters: Slot,
    /// `IDXGIFactory::MakeWindowAssociation`.
    pub MakeWindowAssociation: Slot,
    /// `IDXGIFactory::GetWindowAssociation`.
    pub GetWindowAssociation: Slot,
    /// `IDXGIFactory::CreateSwapChain`.
    pub CreateSwapChain: Slot,
    /// `IDXGIFactory::CreateSoftwareAdapter`.
    pub CreateSoftwareAdapter: Slot,
    /// `EnumAdapters1`. Slot 12.
    ///
    /// Returns `DXGI_ERROR_NOT_FOUND` past the last adapter, which is a
    /// failure code and is the loop's terminating condition rather than an
    /// error to report.
    pub EnumAdapters1:
        unsafe extern "system" fn(*mut IDXGIFactory1, u32, *mut *mut IDXGIAdapter1) -> HRESULT,
    /// `IsCurrent`.
    pub IsCurrent: Slot,
}

/// `IID_IDXGIFactory1`, `{770aae78-f26f-4dba-a829-253c83d1b387}`.
pub const IID_IDXGIFACTORY1: GUID = GUID {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

/// `DXGI_ERROR_NOT_FOUND`, `0x887A0002`. Past the last adapter.
///
/// An `HRESULT` is signed and these are written as negative literals, which is
/// an invitation to get the two's complement wrong by hand -- and the first
/// version of this constant was wrong by one hex digit, so every enumeration
/// reported a failure instead of stopping. The test below is the guard.
pub const DXGI_ERROR_NOT_FOUND: HRESULT = -0x7785_FFFE;

/// `DXGI_ERROR_DEVICE_REMOVED`, `0x887A0005`. The device is gone.
///
/// A driver update, a timeout-and-reset (TDR), the discrete card being powered
/// down on a hybrid laptop while the integrated part drives the panel. Every
/// call on the device fails from here on, and the only recovery is a new
/// device — or, for this project, the software renderer, which needs no
/// device at all. See [`crate::Error::is_device_lost`].
pub const DXGI_ERROR_DEVICE_REMOVED: HRESULT = -0x7785_FFFB;

/// `DXGI_ERROR_DEVICE_HUNG`, `0x887A0006`. The device stopped responding.
///
/// Reported the same way as removal, because it ends the same way: the driver
/// resets the device and the next call reports it removed.
pub const DXGI_ERROR_DEVICE_HUNG: HRESULT = -0x7785_FFFA;

/// `DXGI_ERROR_DEVICE_RESET`, `0x887A0007`. The device was reset.
///
/// A driver reset the card underneath us. The device object is dead exactly as
/// under [`DXGI_ERROR_DEVICE_REMOVED`]; the code differs only in why.
pub const DXGI_ERROR_DEVICE_RESET: HRESULT = -0x7785_FFF9;

/// `DXGI_MWA_NO_ALT_ENTER`. Leave Alt+Enter to the application.
///
/// Without this DXGI watches the window's messages itself and turns Alt+Enter
/// into exclusive fullscreen. On a hybrid laptop whose discrete card has no
/// outputs of its own — the common case, and this machine's — that is the
/// classic failure: a cross-adapter swapchain asked to go fullscreen on a
/// display it does not drive. The runtime owns fullscreen (§22), so the
/// association is turned off the moment the swapchain exists.
pub const DXGI_MWA_NO_ALT_ENTER: u32 = 1 << 1;

/// `IDXGIFactory`. What a swapchain is the child of, and where the window
/// association lives.
///
/// The DXGI 1.0 interface rather than [`IDXGIFactory1`], because the factory a
/// swapchain hands back through `GetParent` is asked for by identifier, and
/// asking for the oldest interface that has `MakeWindowAssociation` is the one
/// request every DXGI answers.
#[repr(C)]
pub struct IDXGIFactory {
    /// The method table.
    pub vtable: *const IDXGIFactoryVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for IDXGIFactory {}

/// `IDXGIFactory`'s 12 slots, in header order: three from `IUnknown`, four
/// from `IDXGIObject`, and five of its own. [`IDXGIFactory1Vtbl`] is this plus
/// two, and the two tables must agree slot for slot up to here.
#[repr(C)]
pub struct IDXGIFactoryVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface: Slot,
    /// `IUnknown::AddRef`.
    pub AddRef: Slot,
    /// `IUnknown::Release`.
    pub Release: Slot,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`.
    pub GetParent: Slot,
    /// `EnumAdapters`.
    pub EnumAdapters: Slot,
    /// `MakeWindowAssociation`. Slot 8.
    ///
    /// The second argument is an `HWND`, and the flags are `DXGI_MWA_*`.
    pub MakeWindowAssociation:
        unsafe extern "system" fn(*mut IDXGIFactory, *mut c_void, u32) -> HRESULT,
    /// `GetWindowAssociation`.
    pub GetWindowAssociation: Slot,
    /// `CreateSwapChain`.
    pub CreateSwapChain: Slot,
    /// `CreateSoftwareAdapter`.
    pub CreateSoftwareAdapter: Slot,
}

/// `IID_IDXGIFactory`, `{7b7166ec-21c7-44ae-b21a-c9ae321ae369}`.
pub const IID_IDXGIFACTORY: GUID = GUID {
    data1: 0x7b71_66ec,
    data2: 0x21c7,
    data3: 0x44ae,
    data4: [0xb2, 0x1a, 0xc9, 0xae, 0x32, 0x1a, 0xe3, 0x69],
};

/// `ID3D11Query`.
///
/// Derives from `ID3D11Asynchronous`, which derives from `ID3D11DeviceChild`.
/// Nothing here calls a method on it — a query is created, handed to the
/// context's `Begin`/`End`/`GetData`, and released — so only the vtable pointer
/// is declared, as with every other leaf interface in this file.
#[repr(C)]
pub struct ID3D11Query {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11Query {}

impl ID3D11Query {
    /// Reinterprets a query as the `ID3D11Asynchronous` its vtable begins with.
    ///
    /// `Begin`, `End` and `GetData` all take an `ID3D11Asynchronous*`. A
    /// derived interface starts with its base's layout, so the pointer is the
    /// same address; this exists so that fact is stated once and named, rather
    /// than being a bare cast at three call sites.
    #[must_use]
    pub fn as_asynchronous(query: *mut Self) -> *mut ID3D11Asynchronous {
        query.cast::<ID3D11Asynchronous>()
    }
}

/// `ID3D11Asynchronous`. The base a query is passed to the context as.
#[repr(C)]
pub struct ID3D11Asynchronous {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11Asynchronous {}

/// `D3D11_QUERY_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_QUERY_DESC {
    /// Which kind of query.
    pub Query: u32,
    /// `D3D11_QUERY_MISC_FLAG`; none are used here.
    pub MiscFlags: u32,
}

/// `D3D11_QUERY_TIMESTAMP`. Third in the `D3D11_QUERY` enumeration.
///
/// The values are small and adjacent, so a wrong one still *creates* a query
/// and fails later at `GetData` with `E_INVALIDARG` -- because a different kind
/// of query returns a different size of answer. A first version had 8 and 7
/// here, which are stream-output queries, and that is exactly how it presented.
pub const D3D11_QUERY_TIMESTAMP: u32 = 2;

/// `D3D11_QUERY_TIMESTAMP_DISJOINT`. Fourth.
pub const D3D11_QUERY_TIMESTAMP_DISJOINT: u32 = 3;

/// What a `TIMESTAMP_DISJOINT` query returns.
///
/// `Frequency` is the tick rate of the counter the timestamps are in.
/// `Disjoint` being non-zero means the GPU's clock changed rate during the
/// window, which makes every timestamp inside it meaningless — the reason this
/// query exists, and the reason a measurement must check it rather than divide
/// and hope.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_QUERY_DATA_TIMESTAMP_DISJOINT {
    /// Ticks per second.
    pub Frequency: u64,
    /// Non-zero if the timestamps in this window cannot be trusted.
    pub Disjoint: i32,
}

/// `ID3D11DepthStencilState`.
#[repr(C)]
pub struct ID3D11DepthStencilState {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11DepthStencilState {}

/// `ID3D11BlendState`.
#[repr(C)]
pub struct ID3D11BlendState {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11BlendState {}

/// `IDXGISwapChain`.
#[repr(C)]
pub struct IDXGISwapChain {
    /// The method table.
    pub vtable: *const IDXGISwapChainVtbl,
}

// SAFETY: `#[repr(C)]` with a single vtable pointer, and the vtable begins with
// `IUnknownVtbl`'s three slots.
unsafe impl Interface for IDXGISwapChain {}

/// `IDXGISwapChain`'s 18 slots, in header order.
///
/// Inherits `IDXGIDeviceSubObject`, which inherits `IDXGIObject` — hence four
/// private-data slots and a `GetDevice` before anything about presenting.
/// Note that `IDXGIObject`'s order is Set, SetInterface, Get, GetParent, which
/// is *not* the order `ID3D11DeviceChild` uses for the same three names.
#[repr(C)]
pub struct IDXGISwapChainVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IUnknown::AddRef`.
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `IUnknown::Release`.
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `IDXGIObject::SetPrivateData`.
    pub SetPrivateData: Slot,
    /// `IDXGIObject::SetPrivateDataInterface`.
    pub SetPrivateDataInterface: Slot,
    /// `IDXGIObject::GetPrivateData`.
    pub GetPrivateData: Slot,
    /// `IDXGIObject::GetParent`. Slot 6.
    ///
    /// The factory that made the swapchain, asked for by interface identifier.
    /// Typed because it is called: the window association is a factory method,
    /// and this is the only way from a swapchain back to its factory.
    pub GetParent:
        unsafe extern "system" fn(*mut IDXGISwapChain, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IDXGIDeviceSubObject::GetDevice`.
    pub GetDevice: Slot,
    /// `Present`. Slot 9.
    pub Present: unsafe extern "system" fn(*mut IDXGISwapChain, u32, u32) -> HRESULT,
    /// `GetBuffer`. Slot 10.
    pub GetBuffer: unsafe extern "system" fn(
        *mut IDXGISwapChain,
        u32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
    /// `SetFullscreenState`.
    pub SetFullscreenState: Slot,
    /// `GetFullscreenState`.
    pub GetFullscreenState: Slot,
    /// `GetDesc`.
    pub GetDesc: Slot,
    /// `ResizeBuffers`. Slot 14.
    pub ResizeBuffers:
        unsafe extern "system" fn(*mut IDXGISwapChain, u32, u32, u32, u32, u32) -> HRESULT,
    /// `ResizeTarget`.
    pub ResizeTarget: Slot,
    /// `GetContainingOutput`.
    pub GetContainingOutput: Slot,
    /// `GetFrameStatistics`. Slot 17.
    ///
    /// Which present the display last showed, and at which vertical blank:
    /// how a film's pictures are known to have reached the screen when they
    /// were due, rather than when they were handed over.
    pub GetFrameStatistics:
        unsafe extern "system" fn(*mut IDXGISwapChain, *mut DXGI_FRAME_STATISTICS) -> HRESULT,
    /// `GetLastPresentCount`. Slot 18.
    pub GetLastPresentCount: unsafe extern "system" fn(*mut IDXGISwapChain, *mut u32) -> HRESULT,
}

/// `DXGI_FRAME_STATISTICS`: the present the display showed last, and when.
///
/// 32 bytes: three 32-bit counts, then two `LARGE_INTEGER`s at their own
/// eight-byte alignment, which is where the four bytes of padding go.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct DXGI_FRAME_STATISTICS {
    /// The present that was shown, counted as `GetLastPresentCount` counts.
    pub PresentCount: u32,
    /// The vertical blank it was shown at.
    pub PresentRefreshCount: u32,
    /// The vertical blank these figures were sampled at.
    pub SyncRefreshCount: u32,
    /// `QueryPerformanceCounter` at that vertical blank.
    pub SyncQPCTime: i64,
    /// Unused here.
    pub SyncGPUTime: i64,
}

/// `DXGI_ERROR_FRAME_STATISTICS_DISJOINT`: the statistics were interrupted
/// -- a mode change, the window moved to another display -- and say nothing
/// about the presents either side of it.
pub const DXGI_ERROR_FRAME_STATISTICS_DISJOINT: HRESULT = -0x7785_FFF5;

/// `D3D11_ASYNC_GETDATA_DONOTFLUSH`: ask whether a query has answered
/// without submitting the work in front of it.
pub const D3D11_ASYNC_GETDATA_DONOTFLUSH: u32 = 1;

/// `IID_ID3D11Texture2D`, for asking a swapchain for its back buffer.
///
/// `GetBuffer` is one of the few calls here that genuinely needs an interface
/// id: it can return any interface the buffer supports, and this says which.
pub const IID_ID3D11TEXTURE2D: GUID = GUID {
    data1: 0x6f15aaf2,
    data2: 0xd208,
    data3: 0x4e89,
    data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
};

/// `ID3D11ShaderResourceView`.
#[repr(C)]
pub struct ID3D11ShaderResourceView {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11ShaderResourceView {}

/// `ID3D11SamplerState`.
#[repr(C)]
pub struct ID3D11SamplerState {
    /// The method table, as much of it as is declared.
    pub vtable: *const IUnknownVtbl,
}

// SAFETY: as `ID3D11Resource`.
unsafe impl Interface for ID3D11SamplerState {}

/// `ID3DBlob`: a length and a block of bytes, which is what a compiled shader
/// and a compiler diagnostic both come back as.
#[repr(C)]
pub struct ID3DBlob {
    /// The method table.
    pub vtable: *const ID3DBlobVtbl,
}

// SAFETY: `#[repr(C)]` with a single vtable pointer, and `ID3DBlobVtbl` begins
// with `IUnknownVtbl`'s three slots.
unsafe impl Interface for ID3DBlob {}

/// `ID3DBlob`'s five slots, in header order.
#[repr(C)]
pub struct ID3DBlobVtbl {
    /// `IUnknown::QueryInterface`.
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    /// `IUnknown::AddRef`.
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `IUnknown::Release`.
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
    /// `GetBufferPointer`. Slot 4.
    pub GetBufferPointer: unsafe extern "system" fn(*mut ID3DBlob) -> *mut c_void,
    /// `GetBufferSize`. Slot 5.
    pub GetBufferSize: unsafe extern "system" fn(*mut ID3DBlob) -> usize,
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

#[link(name = "d3d11")]
unsafe extern "system" {
    /// Creates a device and its immediate context.
    ///
    /// `pAdapter` null with a driver type picks the adapter; the two are
    /// mutually exclusive, and passing both is the usual way to get
    /// `E_INVALIDARG` out of this.
    pub fn D3D11CreateDevice(
        pAdapter: *mut c_void,
        DriverType: u32,
        Software: *mut c_void,
        Flags: u32,
        pFeatureLevels: *const u32,
        FeatureLevels: u32,
        SDKVersion: u32,
        ppDevice: *mut *mut ID3D11Device,
        pFeatureLevel: *mut u32,
        ppImmediateContext: *mut *mut ID3D11DeviceContext,
    ) -> HRESULT;

    /// Creates a device, its immediate context, and a swapchain in one call.
    ///
    /// One call rather than creating a device and then walking
    /// `IDXGIDevice` -> `IDXGIAdapter` -> `IDXGIFactory` to make a swapchain
    /// from it. That walk is three more interfaces and three more vtables to
    /// transcribe, for a swapchain this one produces directly.
    ///
    /// Declared here beside `D3D11CreateDevice` because `d3d11.dll` is what
    /// exports it. It sat in the `d3dcompiler` block for a while and linked
    /// anyway -- the linker resolves a name against every library on the line,
    /// not only the one the attribute names -- which is exactly why it is worth
    /// writing down: the block is documentation about where a symbol comes
    /// from, and a wrong one is a wrong statement the build cannot contradict.
    #[allow(clippy::too_many_arguments)]
    pub fn D3D11CreateDeviceAndSwapChain(
        pAdapter: *mut c_void,
        DriverType: u32,
        Software: *mut c_void,
        Flags: u32,
        pFeatureLevels: *const u32,
        FeatureLevels: u32,
        SDKVersion: u32,
        pSwapChainDesc: *const DXGI_SWAP_CHAIN_DESC,
        ppSwapChain: *mut *mut IDXGISwapChain,
        ppDevice: *mut *mut ID3D11Device,
        pFeatureLevel: *mut u32,
        ppImmediateContext: *mut *mut ID3D11DeviceContext,
    ) -> HRESULT;
}

#[link(name = "dxgi")]
unsafe extern "system" {
    /// Creates a DXGI factory, which is how the machine's adapters are listed.
    ///
    /// `D3D11CreateDevice` with a null adapter takes DXGI's *first* adapter,
    /// which on a machine with more than one is not necessarily the one a
    /// presentation should run on. ADR-0016 has the measurement that made this
    /// call necessary.
    ///
    /// The `1` is the DXGI 1.1 entry point. It is what supports
    /// `EnumAdapters1`, and therefore the only way to ask whether an adapter is
    /// a software rasterizer rather than a card.
    pub fn CreateDXGIFactory1(riid: *const GUID, ppFactory: *mut *mut c_void) -> HRESULT;
}

#[link(name = "d3dcompiler")]
unsafe extern "system" {
    /// Compiles HLSL to bytecode.
    ///
    /// From `d3dcompiler_47.dll`, which ships with Windows 10 and later. An
    /// operating-system call like any other here (ADR-0001), not a dependency:
    /// the alternative is running `fxc` at build time and committing opaque
    /// bytecode blobs, which trades a runtime cost this project has not
    /// measured for a build-time SDK requirement and an unreadable artefact.
    ///
    /// `ppErrorMsgs` receives the diagnostics, and is the only place a shader
    /// syntax error is ever reported -- dropping it leaves an `HRESULT` and no
    /// idea which line.
    #[allow(clippy::too_many_arguments)]
    pub fn D3DCompile(
        pSrcData: *const c_void,
        SrcDataSize: usize,
        pSourceName: *const u8,
        pDefines: *const c_void,
        pInclude: *mut c_void,
        pEntrypoint: *const u8,
        pTarget: *const u8,
        Flags1: u32,
        Flags2: u32,
        ppCode: *mut *mut ID3DBlob,
        ppErrorMsgs: *mut *mut ID3DBlob,
    ) -> HRESULT;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vtable structs are position-dependent, so their *size* is the one
    /// mechanical check available: a slot accidentally deleted or duplicated
    /// changes it, and every slot below shifts.
    #[test]
    fn the_vtables_have_the_lengths_the_headers_do() {
        let word = size_of::<Slot>();
        assert_eq!(
            size_of::<ID3D11DeviceVtbl>(),
            43 * word,
            "ID3D11Device has 43 methods: 3 from IUnknown and 40 of its own"
        );
        assert_eq!(
            size_of::<IDXGISwapChainVtbl>(),
            18 * word,
            "IDXGISwapChain has 18 methods: 3 from IUnknown, 4 from IDXGIObject, 1 from \
             IDXGIDeviceSubObject, and 10 of its own"
        );
        assert_eq!(
            size_of::<IDXGIDeviceVtbl>(),
            12 * word,
            "IDXGIDevice has 12 methods: 3 from IUnknown, 4 from IDXGIObject, and 5 of its own"
        );
        assert_eq!(
            size_of::<IDXGIDevice1Vtbl>(),
            14 * word,
            "IDXGIDevice1 has 14 methods: IDXGIDevice's 12 and 2 of its own"
        );
        assert_eq!(
            size_of::<IDXGIAdapterVtbl>(),
            10 * word,
            "IDXGIAdapter has 10 methods: 3 from IUnknown, 4 from IDXGIObject, and 3 of its own"
        );
        assert_eq!(
            size_of::<IDXGIAdapter1Vtbl>(),
            11 * word,
            "IDXGIAdapter1 is IDXGIAdapter's 10 methods plus GetDesc1"
        );
        assert_eq!(
            size_of::<IDXGIOutputVtbl>(),
            19 * word,
            "IDXGIOutput has 19 methods: 3 from IUnknown, 4 from IDXGIObject, and 12 of its own"
        );
        assert_eq!(std::mem::offset_of!(IDXGIOutputVtbl, GetDesc), 7 * word);
        assert_eq!(
            size_of::<IDXGIFactoryVtbl>(),
            12 * word,
            "IDXGIFactory has 12 methods: 3 from IUnknown, 4 from IDXGIObject, and 5 of its own"
        );
        assert_eq!(
            size_of::<IDXGIFactory1Vtbl>(),
            14 * word,
            "IDXGIFactory1 has 14 methods: 3 from IUnknown, 4 from IDXGIObject, 5 from IDXGIFactory, and 2 of its own"
        );
        // The two factory tables describe one object seen through two
        // interfaces, so the slot this crate calls must sit at the same
        // position in both. `offset_of!` is the compile-time form of reading
        // down the header beside them.
        assert_eq!(
            std::mem::offset_of!(IDXGIFactoryVtbl, MakeWindowAssociation),
            std::mem::offset_of!(IDXGIFactory1Vtbl, MakeWindowAssociation),
            "MakeWindowAssociation is slot 8 of both factory tables"
        );
        assert_eq!(std::mem::offset_of!(IDXGIFactoryVtbl, MakeWindowAssociation), 8 * word);
        assert_eq!(std::mem::offset_of!(IDXGISwapChainVtbl, GetParent), 6 * word);
        assert_eq!(std::mem::offset_of!(IDXGISwapChainVtbl, GetFrameStatistics), 16 * word);
        assert_eq!(std::mem::offset_of!(IDXGISwapChainVtbl, GetLastPresentCount), 17 * word);
        assert_eq!(
            size_of::<ID3D11DeviceContextVtbl>(),
            115 * word,
            "ID3D11DeviceContext has 115 methods: 3 from IUnknown, 4 from ID3D11DeviceChild, \
             and 108 of its own"
        );
    }

    #[test]
    fn a_descriptor_is_the_size_the_header_says() {
        // Passed by pointer to a driver that reads them positionally, so a
        // wrong size is a wrong read with no diagnostic.
        assert_eq!(size_of::<D3D11_TEXTURE2D_DESC>(), 44);
        assert_eq!(size_of::<D3D11_VIEWPORT>(), 24);
        assert_eq!(size_of::<DXGI_SAMPLE_DESC>(), 8);
        // The widest member of each union is three words: `Texture2DArray`.
        assert_eq!(size_of::<D3D11_RENDER_TARGET_VIEW_DESC>(), 20);
        assert_eq!(size_of::<D3D11_DEPTH_STENCIL_VIEW_DESC>(), 24);
        assert_eq!(size_of::<D3D11_DEPTH_STENCILOP_DESC>(), 16);
        assert_eq!(size_of::<D3D11_DEPTH_STENCIL_DESC>(), 52);
        assert_eq!(size_of::<D3D11_RENDER_TARGET_BLEND_DESC>(), 32);
        assert_eq!(size_of::<D3D11_BLEND_DESC>(), 264);
        assert_eq!(size_of::<D3D11_BUFFER_DESC>(), 24);
        assert_eq!(size_of::<D3D11_RASTERIZER_DESC>(), 40);
        assert_eq!(size_of::<D3D11_SHADER_RESOURCE_VIEW_DESC>(), 24);
        assert_eq!(size_of::<D3D11_SAMPLER_DESC>(), 52);
        assert_eq!(size_of::<DXGI_RATIONAL>(), 8);
        assert_eq!(size_of::<DXGI_MODE_DESC>(), 28);
        assert_eq!(size_of::<DXGI_SWAP_CHAIN_DESC>(), 72);
        // 304 and 312: the `Flags` on the second is padded out to the
        // struct's eight-byte alignment, so the difference is not four.
        assert_eq!(size_of::<DXGI_ADAPTER_DESC>(), 304);
        assert_eq!(size_of::<DXGI_ADAPTER_DESC1>(), 312);
        // 64 of name, 16 of rectangle, two 32-bit fields, then the handle.
        assert_eq!(size_of::<DXGI_OUTPUT_DESC>(), 96);
        assert_eq!(std::mem::offset_of!(DXGI_OUTPUT_DESC, Monitor), 88);
        assert_eq!(size_of::<DXGI_FRAME_STATISTICS>(), 32);
        assert_eq!(std::mem::offset_of!(DXGI_FRAME_STATISTICS, SyncQPCTime), 16);
    }

    #[test]
    fn an_error_constant_is_the_code_the_header_prints() {
        // Written negative, read hexadecimal, and off by a digit once. An
        // `HRESULT` that is nearly right is worse than one that is wrong: the
        // comparison silently never matches, and the loop it terminates
        // reports a failure instead of finishing.
        assert_eq!(DXGI_ERROR_NOT_FOUND as u32, 0x887A_0002);
        assert_eq!(DXGI_ERROR_DEVICE_REMOVED as u32, 0x887A_0005);
        assert_eq!(DXGI_ERROR_DEVICE_HUNG as u32, 0x887A_0006);
        assert_eq!(DXGI_ERROR_DEVICE_RESET as u32, 0x887A_0007);
        // And every one of them is a failure by sign, which is what `check`
        // tests: a device-lost code that came out positive would be treated as
        // success and the next call would be the one to fail.
        for code in [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_RESET] {
            assert!(code < 0, "{code:#x}");
        }
    }

    #[test]
    fn an_enum_constant_is_the_value_the_header_gives_it() {
        // `D3D11_RTV_DIMENSION` counts UNKNOWN, BUFFER, TEXTURE1D,
        // TEXTURE1DARRAY, TEXTURE2D: four steps from zero, not three. Pinned
        // because it was wrong once and nothing read it.
        assert_eq!(D3D11_RTV_DIMENSION_TEXTURE2D, 4);
        assert_eq!(DXGI_MWA_NO_ALT_ENTER, 2, "DXGI_MWA_NO_WINDOW_CHANGES is 1, ALT_ENTER is 2");
    }
}

// ---- D3DKMT: what the kernel knows about an adapter -------------------------
//
// `dxgkrnl` classifies every adapter -- render-capable, display-capable,
// hybrid discrete or integrated, an indirect (virtual) display -- and `dxdiag`
// prints that classification as "Hybrid Graphics GPU". DXGI does not expose
// it, and it is the one fact that says whether a swapchain on a card that
// drives no display has a supported path to the screen at all (ADR-0016, third
// amendment). These three calls are the documented user-mode door to it, and
// live in `gdi32.dll`.

/// `D3DKMT_OPENADAPTERFROMLUID`: the LUID in, a kernel handle out.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_OPENADAPTERFROMLUID {
    /// The adapter's locally unique identifier, as `DXGI_ADAPTER_DESC1` gives it.
    pub AdapterLuid: [u32; 2],
    /// Filled in on success.
    pub hAdapter: u32,
}

/// `D3DKMT_QUERYADAPTERINFO`.
///
/// The pointer sits at offset 8 on x64 because the two `UINT`s before it fill
/// the first eight bytes, and the size after it makes the structure 24 bytes;
/// `tests` asserts both so that a wrong layout fails here rather than as a
/// silently wrong answer.
#[repr(C)]
pub struct D3DKMT_QUERYADAPTERINFO {
    /// The handle from `D3DKMTOpenAdapterFromLuid`.
    pub hAdapter: u32,
    /// Which question: a `KMTQUERYADAPTERINFOTYPE` value.
    pub Type: u32,
    /// Where the answer is written.
    pub pPrivateDriverData: *mut c_void,
    /// How large the answer is.
    pub PrivateDriverDataSize: u32,
}

/// `D3DKMT_CLOSEADAPTER`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_CLOSEADAPTER {
    /// The handle to close.
    pub hAdapter: u32,
}

/// `KMTQAITYPE_ADAPTERTYPE`: asks for a `D3DKMT_ADAPTERTYPE`, a 32-bit
/// bitfield whose bits are the constants below, in declaration order.
pub const KMTQAITYPE_ADAPTERTYPE: u32 = 15;
/// `D3DKMT_ADAPTERTYPE.RenderSupported`.
pub const ADAPTERTYPE_RENDER_SUPPORTED: u32 = 1 << 0;
/// `D3DKMT_ADAPTERTYPE.DisplaySupported`.
pub const ADAPTERTYPE_DISPLAY_SUPPORTED: u32 = 1 << 1;
/// `D3DKMT_ADAPTERTYPE.SoftwareDevice`.
pub const ADAPTERTYPE_SOFTWARE_DEVICE: u32 = 1 << 2;
/// `D3DKMT_ADAPTERTYPE.PostDevice`: the adapter the firmware posted on.
pub const ADAPTERTYPE_POST_DEVICE: u32 = 1 << 3;
/// `D3DKMT_ADAPTERTYPE.HybridDiscrete`: a render-only card in a hybrid
/// system, whose frames the integrated part scans out for it.
pub const ADAPTERTYPE_HYBRID_DISCRETE: u32 = 1 << 4;
/// `D3DKMT_ADAPTERTYPE.HybridIntegrated`.
pub const ADAPTERTYPE_HYBRID_INTEGRATED: u32 = 1 << 5;
/// `D3DKMT_ADAPTERTYPE.IndirectDisplayDevice`: a virtual display driver.
pub const ADAPTERTYPE_INDIRECT_DISPLAY: u32 = 1 << 6;

#[allow(missing_docs)]
#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn D3DKMTOpenAdapterFromLuid(open: *mut D3DKMT_OPENADAPTERFROMLUID) -> i32;
    pub fn D3DKMTQueryAdapterInfo(query: *const D3DKMT_QUERYADAPTERINFO) -> i32;
    pub fn D3DKMTCloseAdapter(close: *const D3DKMT_CLOSEADAPTER) -> i32;
}

#[cfg(test)]
mod kmt_layout {
    use super::*;

    #[test]
    fn the_query_structure_matches_the_x64_layout() {
        assert_eq!(size_of::<D3DKMT_QUERYADAPTERINFO>(), 24);
        assert_eq!(std::mem::offset_of!(D3DKMT_QUERYADAPTERINFO, pPrivateDriverData), 8);
        assert_eq!(std::mem::offset_of!(D3DKMT_QUERYADAPTERINFO, PrivateDriverDataSize), 16);
        assert_eq!(size_of::<D3DKMT_OPENADAPTERFROMLUID>(), 12);
        assert_eq!(std::mem::offset_of!(D3DKMT_OPENADAPTERFROMLUID, hAdapter), 8);
    }
}
