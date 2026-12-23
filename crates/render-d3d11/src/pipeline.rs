//! The one shader pair, and the state a draw needs around it.
//!
//! Deliberately small: a vertex is a position and a colour, the vertex shader
//! passes both through, and the pixel shader returns the colour. Every 2D
//! primitive this backend will draw is triangles of that shape, so the pipeline
//! is a fixed cost rather than something that grows per primitive.
//!
//! # Coordinates
//!
//! Vertices arrive in **clip space** already: x and y in −1..1, y upwards.
//! The conversion from device pixels happens on the CPU, in [`Vertex::at`],
//! because the CPU is already computing transforms and this keeps the shader
//! free of a constant buffer it would otherwise need for the viewport size.
//! That decision is worth revisiting when there is a real draw loop; it is not
//! worth a constant buffer yet.
//!
//! Design: `docs/architecture/render-d3d11.md`

use crate::com::{ComPtr, E_POINTER, Error, Result, check};
use crate::sys;
use stage_core::FillRule;
use std::ffi::c_void;
use std::ptr;

/// The whole shader source. Kept as one string so the two halves cannot drift
/// apart in their vertex layout, which is the thing that would silently produce
/// a black screen.
const SHADER: &str = r#"
struct VSIn  { float2 pos : POSITION; float4 col : COLOR; float2 uv : TEXCOORD; };
struct VSOut { float4 pos : SV_POSITION; float4 col : COLOR; float2 uv : TEXCOORD; };

Texture2D    image : register(t0);
SamplerState samp  : register(s0);

VSOut vs_main(VSIn input) {
    VSOut output;
    output.pos = float4(input.pos, 0.0, 1.0);
    output.col = input.col;
    output.uv  = input.uv;
    return output;
}

float4 ps_main(VSOut input) : SV_TARGET {
    // Premultiplied. See `blend`.
    return float4(input.col.rgb * input.col.a, input.col.a);
}

// The texel is stored premultiplied, because that is what may be interpolated:
// blending un-premultiplied colour is wrong wherever alpha varies, and it is
// why `stage_render::Texture` stores it that way. The blend state takes
// premultiplied colour too (`ONE`/`INV_SRC_ALPHA`), so the tap goes straight
// through and the only thing left to apply is the node's opacity. This comment
// used to say the value was un-premultiplied after the tap, which was true of
// an older blend state and has not been true since.
//
// Node opacity rides in the vertex colour's alpha rather than a constant
// buffer. It is one number per draw and this avoids a whole binding.
//
// Magnified, a texel is drawn as a square of its own colour with an edge one
// device pixel wide, rather than blurred across the gap to the next: the
// sample point is pulled to its texel's centre except within half a pixel of
// an edge. This is `sharpen` in `stage_render::texture`, the same arithmetic,
// so the two renderers agree. `fwidth` is the texels one pixel spans; at one
// or more the image is not magnified and the point is left where it is.
float4 ps_image(VSOut input) : SV_TARGET {
    float2 size;
    image.GetDimensions(size.x, size.y);
    float2 t = input.uv * size;
    float2 zoom = 1.0 / max(fwidth(t), 1e-6);
    float2 edge = round(t);
    float2 crisp = edge + clamp((t - edge) * zoom, -0.5, 0.5);
    float2 at = zoom > 1.0 ? crisp : t;
    // The texture is stored premultiplied, because a filter has to interpolate
    // it that way. This used to divide the alpha back out so the straight-alpha
    // blend could multiply it in again; now that the blend takes premultiplied
    // colour, the round trip is gone. One fewer divide, and one fewer place for
    // eight-bit precision to be lost at low alpha.
    return image.Sample(samp, at / size) * input.col.a;
}
"#;

/// One vertex: a clip-space position, a straight-line RGBA colour, and a
/// texture coordinate.
///
/// One layout for both pixel shaders rather than two. A fill leaves `uv` at
/// zero and an image leaves `color` at white-with-opacity; the eight wasted
/// bytes on a fill buy one input layout, one vertex shader and one buffer path,
/// which is worth more than they cost.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Vertex {
    /// Clip-space position, x and y in −1..1 with y upwards.
    pub position: [f32; 2],
    /// Straight-line, non-premultiplied RGBA. For an image, only the alpha is
    /// read, and it carries the node's opacity.
    pub color: [f32; 4],
    /// Normalised texture coordinate. Ignored by the fill shader.
    pub uv: [f32; 2],
}

impl Vertex {
    /// A vertex at a device pixel, in a target of the given size.
    ///
    /// Device pixels have y downwards from the top-left corner and clip space
    /// has y upwards from the centre, so this flips as well as scales. Getting
    /// that backwards produces a picture that looks plausible and is upside
    /// down, which is why the read-back tests check a corner rather than the
    /// middle.
    #[must_use]
    pub fn at(x: f32, y: f32, size: (u32, u32), color: [f32; 4]) -> Self {
        let (width, height) = (size.0 as f32, size.1 as f32);
        Self { position: [x / width * 2.0 - 1.0, 1.0 - y / height * 2.0], color, uv: [0.0, 0.0] }
    }

    /// The same, carrying a texture coordinate.
    #[must_use]
    pub fn textured(x: f32, y: f32, size: (u32, u32), color: [f32; 4], uv: [f32; 2]) -> Self {
        Self { uv, ..Self::at(x, y, size, color) }
    }
}

/// The compiled shaders and the fixed state a draw needs.
///
/// # Filling a path: stencil, then cover
///
/// A general path cannot be drawn by handing triangles to the rasterizer,
/// because a path is not a triangulation: it may be non-convex, may have holes,
/// may cross itself, and means different things under the two fill rules. The
/// standard answer, and the one here, is two passes.
///
/// **Stencil.** Draw a triangle fan from each contour's first point, with
/// colour writes off, incrementing the stencil on front-facing triangles and
/// decrementing on back-facing ones. What accumulates at each pixel is exactly
/// the winding number. For the even-odd rule, invert instead: a pixel covered
/// an odd number of times ends up all ones.
///
/// **Cover.** Draw the path's bounding box with colour writes on, testing the
/// stencil against zero — and zeroing it as it passes, so the buffer is clean
/// for the next path without a second clear.
///
/// Both rules come out of one cover state, which is worth noticing: under
/// even-odd an inside pixel is `0xFF` and under nonzero it is some nonzero
/// winding count, so "not equal to zero" is the test for both.
pub struct Pipeline {
    vertex: ComPtr<sys::ID3D11VertexShader>,
    pixel: ComPtr<sys::ID3D11PixelShader>,
    layout: ComPtr<sys::ID3D11InputLayout>,
    rasterizer: ComPtr<sys::ID3D11RasterizerState>,
    /// Winding-number accumulation, for [`FillRule::NonZero`].
    stencil_nonzero: ComPtr<sys::ID3D11DepthStencilState>,
    /// Parity accumulation, for [`FillRule::EvenOdd`].
    stencil_even_odd: ComPtr<sys::ID3D11DepthStencilState>,
    /// Test against zero, and reset to zero on the way through.
    cover: ComPtr<sys::ID3D11DepthStencilState>,
    /// Colour writes off, for the stencil pass.
    no_color: ComPtr<sys::ID3D11BlendState>,
    /// Colour writes on, for the cover pass.
    color: ComPtr<sys::ID3D11BlendState>,
    /// The pixel shader that samples a texture instead of returning a colour.
    image: ComPtr<sys::ID3D11PixelShader>,
    /// Bilinear, clamped — matching `stage_render::texture::sample_level`.
    sampler: ComPtr<sys::ID3D11SamplerState>,
    /// Neither depth nor stencil, for a draw that is its own shape.
    no_test: ComPtr<sys::ID3D11DepthStencilState>,
    /// The same, restricted to where the depth buffer says a clip allows.
    no_test_clipped: ComPtr<sys::ID3D11DepthStencilState>,
    /// Winding accumulation restricted to a clip, for [`FillRule::NonZero`].
    stencil_nonzero_clipped: ComPtr<sys::ID3D11DepthStencilState>,
    /// The same for [`FillRule::EvenOdd`].
    stencil_even_odd_clipped: ComPtr<sys::ID3D11DepthStencilState>,
    /// Writes depth and nothing else, for laying a clip region down.
    depth_write: ComPtr<sys::ID3D11DepthStencilState>,
    /// Writes depth wherever a stencil pass says a path does **not** cover.
    ///
    /// How a clip that is not one rectangle reaches the depth buffer: the
    /// path's winding goes into the stencil exactly as a fill's does, and then
    /// a quad over the whole target writes "outside" into depth wherever the
    /// stencil is still zero. One of these per clip in the chain, and what is
    /// left inside is the intersection of all of them -- without anybody
    /// computing an intersection.
    depth_exclude_where_no_stencil: ComPtr<sys::ID3D11DepthStencilState>,
    /// Coverage counting for a *union*: every triangle adds one, whichever way
    /// it faces, and the count stops at 255.
    ///
    /// For a stroke. See [`Pipeline::begin_union`].
    stencil_union: ComPtr<sys::ID3D11DepthStencilState>,
    /// The same, restricted to a clip.
    stencil_union_clipped: ComPtr<sys::ID3D11DepthStencilState>,
}

impl Pipeline {
    /// Compiles the shaders and builds the state.
    ///
    /// Done once per device. Compilation is a few milliseconds and happens
    /// while a deck is opening, not while it is being presented.
    ///
    /// # Safety
    ///
    /// `device` must be a live `ID3D11Device`, and the returned pipeline may
    /// only be bound to a context belonging to it — a shader is owned by the
    /// device that compiled it, and binding one elsewhere is undefined rather
    /// than an error.
    pub unsafe fn new(device: *mut sys::ID3D11Device) -> Result<Self> {
        let vertex_code = compile("vs_main", "vs_5_0")?;
        let pixel_code = compile("ps_main", "ps_5_0")?;

        let mut vertex: *mut sys::ID3D11VertexShader = ptr::null_mut();
        // SAFETY: `device` is a live device; the blob is live and its pointer
        // and length come from itself; a null class-linkage is what a shader
        // with no interfaces takes.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateVertexShader;
            f(device, vertex_code.data(), vertex_code.len(), ptr::null_mut(), &raw mut vertex)
        };
        check("ID3D11Device::CreateVertexShader", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let vertex = unsafe { ComPtr::from_raw(vertex) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateVertexShader", E_POINTER))?;

        let mut pixel: *mut sys::ID3D11PixelShader = ptr::null_mut();
        // SAFETY: as above.
        let hr = unsafe {
            let f = (*(*device).vtable).CreatePixelShader;
            f(device, pixel_code.data(), pixel_code.len(), ptr::null_mut(), &raw mut pixel)
        };
        check("ID3D11Device::CreatePixelShader", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let pixel = unsafe { ComPtr::from_raw(pixel) }
            .ok_or_else(|| Error::new("ID3D11Device::CreatePixelShader", E_POINTER))?;

        // The semantic names are matched against the *vertex shader's* input
        // signature by name, so these strings and the HLSL above have to agree.
        // They are the one link between the two that the compiler cannot check.
        let elements = [
            sys::D3D11_INPUT_ELEMENT_DESC {
                SemanticName: c"POSITION".as_ptr().cast::<u8>(),
                SemanticIndex: 0,
                Format: sys::DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: sys::D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            sys::D3D11_INPUT_ELEMENT_DESC {
                SemanticName: c"COLOR".as_ptr().cast::<u8>(),
                SemanticIndex: 0,
                Format: sys::DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: sys::D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            sys::D3D11_INPUT_ELEMENT_DESC {
                SemanticName: c"TEXCOORD".as_ptr().cast::<u8>(),
                SemanticIndex: 0,
                Format: sys::DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 24,
                InputSlotClass: sys::D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout: *mut sys::ID3D11InputLayout = ptr::null_mut();
        // SAFETY: `device` is live; `elements` is a live local and its length
        // matches; the bytecode is the vertex shader's, which is what this call
        // validates the layout against.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateInputLayout;
            f(
                device,
                elements.as_ptr(),
                elements.len() as u32,
                vertex_code.data(),
                vertex_code.len(),
                &raw mut layout,
            )
        };
        check("ID3D11Device::CreateInputLayout", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let layout = unsafe { ComPtr::from_raw(layout) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateInputLayout", E_POINTER))?;

        let raster = sys::D3D11_RASTERIZER_DESC {
            FillMode: sys::D3D11_FILL_SOLID,
            // Stated rather than defaulted; see the constant.
            CullMode: sys::D3D11_CULL_NONE,
            FrontCounterClockwise: 0,
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: 1,
            ScissorEnable: 0,
            // On, because the target is multisampled. It selects the
            // multisample rasterization rules rather than the single-sample
            // ones, and leaving it off on a multisampled target is a documented
            // way to get edges that are almost but not quite antialiased.
            MultisampleEnable: 1,
            AntialiasedLineEnable: 0,
        };
        let mut rasterizer: *mut sys::ID3D11RasterizerState = ptr::null_mut();
        // SAFETY: `device` is live and `raster` is a live local of the layout
        // the header describes.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateRasterizerState;
            f(device, &raw const raster, &raw mut rasterizer)
        };
        check("ID3D11Device::CreateRasterizerState", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let rasterizer = unsafe { ComPtr::from_raw(rasterizer) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateRasterizerState", E_POINTER))?;

        // Depth is never used: this is a 2D renderer and z-order is draw
        // order (§12). The depth-stencil buffer exists for its stencil half.
        let winding = |pass_front: u32, pass_back: u32| sys::D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: 0,
            DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: sys::D3D11_COMPARISON_NEVER,
            StencilEnable: 1,
            StencilReadMask: 0xFF,
            StencilWriteMask: 0xFF,
            FrontFace: sys::D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: sys::D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: sys::D3D11_STENCIL_OP_KEEP,
                StencilPassOp: pass_front,
                StencilFunc: sys::D3D11_COMPARISON_ALWAYS,
            },
            BackFace: sys::D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: sys::D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: sys::D3D11_STENCIL_OP_KEEP,
                StencilPassOp: pass_back,
                StencilFunc: sys::D3D11_COMPARISON_ALWAYS,
            },
        };
        let stencil_nonzero = depth_stencil(
            device,
            &winding(sys::D3D11_STENCIL_OP_INCR, sys::D3D11_STENCIL_OP_DECR),
        )?;
        let stencil_even_odd = depth_stencil(
            device,
            &winding(sys::D3D11_STENCIL_OP_INVERT, sys::D3D11_STENCIL_OP_INVERT),
        )?;

        // Clipped variants restrict the *stencil* pass rather than the cover
        // pass, which matters: winding that accumulated outside the clip would
        // still be there when the cover pass zeroed only what it painted, and
        // would leak into the next path. Restricting where winding is written
        // at all leaves nothing to leak.
        //
        // `EQUAL` against a depth buffer holding zero inside the clip and one
        // outside it, with the shader emitting zero. Depth is never written
        // here, only read.
        let clipped = |mut desc: sys::D3D11_DEPTH_STENCIL_DESC| {
            desc.DepthEnable = 1;
            desc.DepthFunc = sys::D3D11_COMPARISON_EQUAL;
            desc
        };
        let stencil_nonzero_clipped = depth_stencil(
            device,
            &clipped(winding(sys::D3D11_STENCIL_OP_INCR, sys::D3D11_STENCIL_OP_DECR)),
        )?;
        let stencil_even_odd_clipped = depth_stencil(
            device,
            &clipped(winding(sys::D3D11_STENCIL_OP_INVERT, sys::D3D11_STENCIL_OP_INVERT)),
        )?;

        // A union rather than a winding: both faces add, and the count
        // saturates. See `begin_union` for why a stroke cannot use the wrapping
        // pair above and a fill cannot use this.
        let stencil_union = depth_stencil(
            device,
            &winding(sys::D3D11_STENCIL_OP_INCR_SAT, sys::D3D11_STENCIL_OP_INCR_SAT),
        )?;
        let stencil_union_clipped = depth_stencil(
            device,
            &clipped(winding(sys::D3D11_STENCIL_OP_INCR_SAT, sys::D3D11_STENCIL_OP_INCR_SAT)),
        )?;

        // Draw where the stencil is not zero, and zero it on the way through so
        // the next path starts clean. Cheaper than clearing the whole buffer
        // per path, and exactly as correct: the only pixels that can be nonzero
        // are the ones this path just wrote.
        let cover_op = sys::D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: sys::D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: sys::D3D11_STENCIL_OP_KEEP,
            StencilPassOp: sys::D3D11_STENCIL_OP_ZERO,
            StencilFunc: sys::D3D11_COMPARISON_NOT_EQUAL,
        };
        let cover = depth_stencil(
            device,
            &sys::D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: 0,
                DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: sys::D3D11_COMPARISON_NEVER,
                StencilEnable: 1,
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: cover_op,
                BackFace: cover_op,
            },
        )?;

        let image_code = compile("ps_image", "ps_5_0")?;
        let mut image: *mut sys::ID3D11PixelShader = ptr::null_mut();
        // SAFETY: as the other shader creations above.
        let hr = unsafe {
            let f = (*(*device).vtable).CreatePixelShader;
            f(device, image_code.data(), image_code.len(), ptr::null_mut(), &raw mut image)
        };
        check("ID3D11Device::CreatePixelShader (image)", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let image = unsafe { ComPtr::from_raw(image) }
            .ok_or_else(|| Error::new("ID3D11Device::CreatePixelShader (image)", E_POINTER))?;

        // Bilinear and clamped, which is exactly what `sample_level` does: it
        // puts texel centres at half-integers and clamps the four taps to the
        // level's extent. A texture is uploaded with one level, chosen by the
        // software renderer's own rule, so nothing here selects a mip. A
        // magnified image is crisp by where `ps_image` samples, not by the
        // filter: point sampling would draw uneven blocks at a zoom that is not
        // a whole number, and staircase a turned image's texel edges.
        let sampler_desc = sys::D3D11_SAMPLER_DESC {
            Filter: sys::D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: sys::D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: sys::D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: sys::D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: sys::D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: sys::D3D11_FLOAT32_MAX,
        };
        let mut sampler: *mut sys::ID3D11SamplerState = ptr::null_mut();
        // SAFETY: `device` is live and the descriptor is a live local.
        let hr = unsafe {
            let f = (*(*device).vtable).CreateSamplerState;
            f(device, &raw const sampler_desc, &raw mut sampler)
        };
        check("ID3D11Device::CreateSamplerState", hr)?;
        // SAFETY: the call succeeded, so the out-parameter holds a reference.
        let sampler = unsafe { ComPtr::from_raw(sampler) }
            .ok_or_else(|| Error::new("ID3D11Device::CreateSamplerState", E_POINTER))?;

        let no_test = depth_stencil(
            device,
            &sys::D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: 0,
                DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: sys::D3D11_COMPARISON_NEVER,
                StencilEnable: 0,
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: cover_op,
                BackFace: cover_op,
            },
        )?;

        let no_test_clipped = depth_stencil(
            device,
            &sys::D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: 1,
                DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: sys::D3D11_COMPARISON_EQUAL,
                StencilEnable: 0,
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: cover_op,
                BackFace: cover_op,
            },
        )?;

        // Laying a clip region into depth: write it everywhere the quad covers,
        // test nothing, touch neither colour nor stencil.
        let depth_write = depth_stencil(
            device,
            &sys::D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: 1,
                DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: sys::D3D11_COMPARISON_ALWAYS,
                StencilEnable: 0,
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: cover_op,
                BackFace: cover_op,
            },
        )?;

        // The other half of laying a general clip down: write depth where the
        // stencil is *zero*, which is where the clip's path does not reach, and
        // leave the stencil alone -- it is cleared afterwards, because what the
        // winding pass wrote is everywhere this does not draw.
        let outside = sys::D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: sys::D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: sys::D3D11_STENCIL_OP_KEEP,
            StencilPassOp: sys::D3D11_STENCIL_OP_KEEP,
            StencilFunc: sys::D3D11_COMPARISON_EQUAL,
        };
        let depth_exclude_where_no_stencil = depth_stencil(
            device,
            &sys::D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: 1,
                DepthWriteMask: sys::D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: sys::D3D11_COMPARISON_ALWAYS,
                StencilEnable: 1,
                StencilReadMask: 0xFF,
                StencilWriteMask: 0xFF,
                FrontFace: outside,
                BackFace: outside,
            },
        )?;

        let no_color = blend(device, 0, false)?;
        let color = blend(device, sys::D3D11_COLOR_WRITE_ENABLE_ALL, true)?;

        Ok(Self {
            vertex,
            pixel,
            layout,
            rasterizer,
            stencil_nonzero,
            stencil_even_odd,
            cover,
            no_color,
            color,
            image,
            sampler,
            no_test,
            no_test_clipped,
            stencil_nonzero_clipped,
            stencil_even_odd_clipped,
            depth_write,
            depth_exclude_where_no_stencil,
            stencil_union,
            stencil_union_clipped,
        })
    }

    /// Binds everything that does not change between draws.
    ///
    /// # Safety
    ///
    /// `context` must be a live immediate context of the device this pipeline
    /// was built on, and must not be in use on another thread.
    pub unsafe fn bind(&self, context: *mut sys::ID3D11DeviceContext) {
        // SAFETY: the caller guarantees the context; every object passed is one
        // this pipeline owns and keeps alive for its own lifetime.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.IASetInputLayout)(context, self.layout.as_raw());
            (vtable.IASetPrimitiveTopology)(context, sys::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            (vtable.VSSetShader)(context, self.vertex.as_raw(), ptr::null(), 0);
            (vtable.PSSetShader)(context, self.pixel.as_raw(), ptr::null(), 0);
            (vtable.RSSetState)(context, self.rasterizer.as_raw());
        }
    }

    /// Switches to accumulating winding into the stencil, drawing no colour.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_stencil(
        &self,
        context: *mut sys::ID3D11DeviceContext,
        rule: FillRule,
        clipped: bool,
    ) {
        let state = match (rule, clipped) {
            (FillRule::NonZero, false) => self.stencil_nonzero.as_raw(),
            (FillRule::EvenOdd, false) => self.stencil_even_odd.as_raw(),
            (FillRule::NonZero, true) => self.stencil_nonzero_clipped.as_raw(),
            (FillRule::EvenOdd, true) => self.stencil_even_odd_clipped.as_raw(),
        };
        // SAFETY: the caller guarantees the context; both state objects are
        // owned by this pipeline and outlive the call.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(context, state, 0);
            (vtable.OMSetBlendState)(context, self.no_color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }

    /// Switches the pixel shader to the one that samples `view`, and binds it.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`], and `view` must be a live shader resource view of
    /// this pipeline's device.
    pub unsafe fn bind_image(
        &self,
        context: *mut sys::ID3D11DeviceContext,
        view: *mut sys::ID3D11ShaderResourceView,
    ) {
        let mut views = [view];
        let mut samplers = [self.sampler.as_raw()];
        // SAFETY: the caller guarantees the context and the view; the sampler
        // is owned by this pipeline and outlives the call; both arrays are live
        // locals of the length being passed.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.PSSetShader)(context, self.image.as_raw(), ptr::null(), 0);
            (vtable.PSSetShaderResources)(context, 0, 1, views.as_mut_ptr());
            (vtable.PSSetSamplers)(context, 0, 1, samplers.as_mut_ptr());
        }
    }

    /// Colour on, blending on, and both tests off.
    ///
    /// For a draw whose geometry is already exactly the shape being drawn — an
    /// image quad — where there is nothing for a stencil pass to work out. The
    /// stencil buffer is left untouched, so an interleaved fill still finds it
    /// zeroed.
    ///
    /// An **explicit** state rather than a null one. Passing null selects
    /// D3D11's default, which has depth testing *enabled* with `LESS`; the
    /// depth buffer here is never cleared, and a quad at depth zero failing
    /// `0 < 0` would draw nothing at all while every call reported success.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_cover_without_stencil(
        &self,
        context: *mut sys::ID3D11DeviceContext,
        clipped: bool,
    ) {
        let state = if clipped { self.no_test_clipped.as_raw() } else { self.no_test.as_raw() };
        // SAFETY: as `begin_stencil`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(context, state, 0);
            (vtable.OMSetBlendState)(context, self.color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }

    /// Switches to counting coverage for a union of convex pieces.
    ///
    /// # Why a stroke does not use the winding states
    ///
    /// A stroke reaches here as *stamps*: one quad per segment, one wedge per
    /// join, one cap per end, each a convex polygon and all of them forced to
    /// one orientation so that they add rather than cancel
    /// (`stage_core::stroke`). The stroke is their union, and a union is
    /// "covered at least once".
    ///
    /// The winding states count with `INCR` and `DECR`, which **wrap**, and
    /// have to: a fan folds back on itself for a non-convex contour and the
    /// count goes negative on the way to the right answer, which only comes out
    /// if eight bits are allowed to pass through 255. But a count that only
    /// ever goes up wraps to *zero* at 256, and zero is "outside": a sample
    /// that exactly 256 stamps cover was not painted. A dense series -- thirty
    /// thousand points across a few hundred pixels, a coastline drawn small --
    /// reaches that, and the software renderer, which has no eight-bit counter
    /// anywhere, drew those samples.
    ///
    /// Saturating is exact here and would be wrong for a fill. Each stamp is
    /// convex, so its fan never folds and every triangle of it lies inside it:
    /// "some triangle covers this sample" is precisely "some stamp does". Both
    /// faces count, so nothing depends on which way the stamps happen to face
    /// once the y axis has been flipped on the way to clip space.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_union(&self, context: *mut sys::ID3D11DeviceContext, clipped: bool) {
        let state =
            if clipped { self.stencil_union_clipped.as_raw() } else { self.stencil_union.as_raw() };
        // SAFETY: as `begin_stencil`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(context, state, 0);
            (vtable.OMSetBlendState)(context, self.no_color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }

    /// Switches to writing clip depth wherever a stencil pass did **not** reach.
    ///
    /// Colour off, depth written, stencil tested against zero and left as it
    /// is. The companion to [`Pipeline::begin_stencil`] for a clip rather than
    /// a fill; the caller sets a viewport whose depth range is the "outside"
    /// value, since the shader emits one depth and this needs the other.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_clip_exclude(&self, context: *mut sys::ID3D11DeviceContext) {
        // SAFETY: as `begin_stencil`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(
                context,
                self.depth_exclude_where_no_stencil.as_raw(),
                0,
            );
            (vtable.OMSetBlendState)(context, self.no_color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }

    /// Switches to writing the depth that a clip is expressed in.
    ///
    /// Colour off, stencil off, depth written wherever the geometry covers.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_clip(&self, context: *mut sys::ID3D11DeviceContext) {
        // SAFETY: as `begin_stencil`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(context, self.depth_write.as_raw(), 0);
            (vtable.OMSetBlendState)(context, self.no_color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }

    /// Switches to drawing colour where the stencil says the path is.
    ///
    /// # Safety
    ///
    /// As [`Pipeline::bind`].
    pub unsafe fn begin_cover(&self, context: *mut sys::ID3D11DeviceContext) {
        // SAFETY: as `begin_stencil`.
        unsafe {
            let vtable = &*(*context).vtable;
            (vtable.OMSetDepthStencilState)(context, self.cover.as_raw(), 0);
            (vtable.OMSetBlendState)(context, self.color.as_raw(), ptr::null(), 0xFFFF_FFFF);
        }
    }
}

/// Creates one depth-stencil state.
fn depth_stencil(
    device: *mut sys::ID3D11Device,
    desc: &sys::D3D11_DEPTH_STENCIL_DESC,
) -> Result<ComPtr<sys::ID3D11DepthStencilState>> {
    let mut state: *mut sys::ID3D11DepthStencilState = ptr::null_mut();
    // SAFETY: `device` is live -- the caller of `Pipeline::new` guarantees it --
    // and `desc` is a live reference of the layout the header describes.
    let hr = unsafe {
        let f = (*(*device).vtable).CreateDepthStencilState;
        f(device, desc, &raw mut state)
    };
    check("ID3D11Device::CreateDepthStencilState", hr)?;
    // SAFETY: the call succeeded, so the out-parameter holds a reference.
    unsafe { ComPtr::from_raw(state) }
        .ok_or_else(|| Error::new("ID3D11Device::CreateDepthStencilState", E_POINTER))
}

/// Creates a blend state that writes the given channels.
///
/// A write mask of zero is how the stencil pass runs geometry through the
/// rasterizer without touching the picture; that state blends nothing, since it
/// writes nothing.
///
/// # Why source-over on a multisampled target is exactly right
///
/// The shader emits **premultiplied** colour, so `ONE` and `INV_SRC_ALPHA` are
/// the source-over factors. This was `SRC_ALPHA` and straight colour, which is
/// algebraically the same thing — `src*a + dst*(1-a)` either way — for as long
/// as the backdrop is opaque, and a target cleared to an opaque page colour
/// stays opaque.
///
/// Premultiplied because that assumption stops holding the moment anything
/// draws into a **transparent** backdrop, which is exactly what an opacity
/// layer is: a subtree composited as a unit needs a target that starts empty.
/// Straight-alpha source-over onto transparency is wrong, and the failure is
/// the quiet kind — colours drift towards black at the edges of the layer.
/// Making the whole backend premultiplied first means layers need no second
/// blend state and no second shader, and it costs the existing paths nothing:
/// every reference image and every agreement test is unchanged by the switch.
///
/// Multisampling does not disturb it, which is the part worth writing down. For
/// a pixel with coverage `c` and source alpha `a`, the software computes
/// `src*(c*a) + dst*(1 - c*a)`. The GPU blends `c` of its samples fully and
/// leaves the rest; the resolve then averages `c*(src*a + dst*(1-a)) +
/// (1-c)*dst`, which multiplies out to the same thing. Coverage and alpha
/// commute, so there is nothing to reconcile.
fn blend(
    device: *mut sys::ID3D11Device,
    write_mask: u8,
    source_over: bool,
) -> Result<ComPtr<sys::ID3D11BlendState>> {
    let target = sys::D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: sys::BOOL::from(source_over),
        SrcBlend: sys::D3D11_BLEND_ONE,
        DestBlend: sys::D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: sys::D3D11_BLEND_OP_ADD,
        // Alpha: `a + dst*(1-a)`, which keeps an opaque target opaque and is
        // what the software renderer's `out_a` computes.
        SrcBlendAlpha: sys::D3D11_BLEND_ONE,
        DestBlendAlpha: sys::D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: sys::D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: write_mask,
    };
    let desc = sys::D3D11_BLEND_DESC {
        AlphaToCoverageEnable: 0,
        IndependentBlendEnable: 0,
        RenderTarget: [target; 8],
    };
    let mut state: *mut sys::ID3D11BlendState = ptr::null_mut();
    // SAFETY: `device` is live and `desc` is a live local.
    let hr = unsafe {
        let f = (*(*device).vtable).CreateBlendState;
        f(device, &raw const desc, &raw mut state)
    };
    check("ID3D11Device::CreateBlendState", hr)?;
    // SAFETY: the call succeeded, so the out-parameter holds a reference.
    unsafe { ComPtr::from_raw(state) }
        .ok_or_else(|| Error::new("ID3D11Device::CreateBlendState", E_POINTER))
}

/// A compiled shader, or the compiler's complaint about it.
struct Blob(ComPtr<sys::ID3DBlob>);

impl Blob {
    fn data(&self) -> *const c_void {
        let raw = self.0.as_raw();
        // SAFETY: `raw` is a live blob this owns, and `GetBufferPointer` is
        // slot 4 of a five-slot table.
        unsafe {
            let f = (*(*raw).vtable).GetBufferPointer;
            f(raw)
        }
    }

    fn len(&self) -> usize {
        let raw = self.0.as_raw();
        // SAFETY: as `data`; `GetBufferSize` is slot 5.
        unsafe {
            let f = (*(*raw).vtable).GetBufferSize;
            f(raw)
        }
    }

    /// The blob read as compiler diagnostics.
    fn message(&self) -> String {
        let (data, len) = (self.data().cast::<u8>(), self.len());
        if data.is_null() || len == 0 {
            return String::new();
        }
        // SAFETY: the blob reports its own pointer and length, and the compiler
        // fills an error blob with text.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        String::from_utf8_lossy(bytes).trim_end_matches(['\0', '\n', '\r']).to_string()
    }
}

/// Compiles one entry point of [`SHADER`].
///
/// A failure here is a bug in this file rather than anything a user did, so the
/// compiler's message is printed rather than swallowed: an `HRESULT` alone
/// leaves no idea which line.
fn compile(entry: &'static str, target: &'static str) -> Result<Blob> {
    let entry_c = std::ffi::CString::new(entry).expect("entry point has no interior nul");
    let target_c = std::ffi::CString::new(target).expect("target has no interior nul");
    let mut code: *mut sys::ID3DBlob = ptr::null_mut();
    let mut errors: *mut sys::ID3DBlob = ptr::null_mut();

    // SAFETY: the source is a live `&str` and its length is its own; the two
    // C strings outlive the call; defines and includes are null, which the
    // source uses neither of; both out-parameters are live locals.
    let hr = unsafe {
        sys::D3DCompile(
            SHADER.as_ptr().cast::<c_void>(),
            SHADER.len(),
            c"stage.hlsl".as_ptr().cast::<u8>(),
            ptr::null(),
            ptr::null_mut(),
            entry_c.as_ptr().cast::<u8>(),
            target_c.as_ptr().cast::<u8>(),
            0,
            0,
            &raw mut code,
            &raw mut errors,
        )
    };

    // The compiler fills the error blob for warnings too, so it is taken
    // whatever happened -- and dropped, which releases it.
    // SAFETY: `D3DCompile` leaves either null or a reference this takes.
    let errors = unsafe { ComPtr::from_raw(errors) }.map(Blob);
    if let Err(error) = check("D3DCompile", hr) {
        if let Some(errors) = errors {
            let message = errors.message();
            if !message.is_empty() {
                // Not a diagnostic a user can act on -- it names a line of the
                // string above -- so it goes to stderr rather than into the
                // error type, which callers show to presenters.
                eprintln!("D3DCompile({entry}, {target}) failed:\n{message}");
            }
        }
        return Err(error);
    }

    // SAFETY: the call succeeded, so `code` holds a reference this takes.
    unsafe { ComPtr::from_raw(code) }.map(Blob).ok_or_else(|| Error::new("D3DCompile", E_POINTER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_pixel_maps_to_the_clip_corner_it_should() {
        let size = (100, 50);
        let black = [0.0; 4];
        // Top-left in device pixels is (-1, +1) in clip space. The y flip is
        // the half of this that is easy to get backwards, and the symptom is a
        // picture that looks fine and is upside down.
        assert_eq!(Vertex::at(0.0, 0.0, size, black).position, [-1.0, 1.0]);
        assert_eq!(Vertex::at(100.0, 50.0, size, black).position, [1.0, -1.0]);
        assert_eq!(Vertex::at(50.0, 25.0, size, black).position, [0.0, 0.0]);
    }

    #[test]
    fn a_vertex_is_laid_out_the_way_the_input_layout_says() {
        // The `AlignedByteOffset` numbers in this file have to match this
        // struct. Nothing else checks them, and the symptom of a mismatch is
        // garbage colours or garbage texture coordinates rather than an error.
        assert_eq!(size_of::<Vertex>(), 32);
        assert_eq!(std::mem::offset_of!(Vertex, position), 0);
        assert_eq!(std::mem::offset_of!(Vertex, color), 8);
        assert_eq!(std::mem::offset_of!(Vertex, uv), 24);
    }
}
