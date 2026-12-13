//! OpenGL renderer of the 3D view (glow, through egui's paint callbacks). Everything GL-specific
//! lives here: `view3d` hands it the CPU meshes, the camera and the viewport rectangle.
//!
//! Each mesh is uploaded once (interleaved position and normal in one VBO, u32 indices in an EBO)
//! and re-uploaded only when `BoardMeshes::generation` changes. Each is drawn with its model matrix
//! (`BoardMeshes::transforms`, identity when there is none), so moving an assembly item only changes
//! a uniform. Opaque meshes are drawn first with
//! depth writes, transparent ones after them with blending and no depth writes. Back faces are
//! drawn too (the meshes are triangle soups), with the normal flipped in the fragment shader.

use super::{designator_of, BoardMeshes, Camera, Scene, SharedScene};
use eframe::egui;
use eframe::egui_glow::{
    self,
    glow::{self, HasContext},
};
use std::sync::Arc;

/// Background of the viewport (the same light grey as the painted 2.5D view).
const BG: [f32; 4] = [0xf6 as f32 / 255.0, 0xf6 as f32 / 255.0, 0xf6 as f32 / 255.0, 1.0];
/// Colour a highlighted (selected) component is mixed towards, and how far.
const HIGHLIGHT: ([f32; 3], f32) = ([0.2, 0.5, 1.0], 0.5);

const VERT_BODY: &str = "
in vec3 a_pos;
in vec3 a_normal;
uniform mat4 u_view_proj;
uniform mat4 u_model;
out vec3 v_normal;
void main() {
    // The model matrix is rigid (rotation and offset), so it turns the normals as they are.
    v_normal = mat3(u_model) * a_normal;
    gl_Position = u_view_proj * u_model * vec4(a_pos, 1.0);
}
";

const FRAG_BODY: &str = "
in vec3 v_normal;
uniform vec3 u_light;
uniform vec4 u_color;
out vec4 out_color;
void main() {
    vec3 n = normalize(v_normal);
    if (!gl_FrontFacing) {
        n = -n;
    }
    float diffuse = max(dot(n, u_light), 0.0);
    out_color = vec4(u_color.rgb * (0.35 + 0.65 * diffuse), u_color.a);
}
";

/// One uploaded mesh.
struct GpuMesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
    color: [f32; 4],
    designator: String,
    transparent: bool,
    /// Index of the part in `BoardMeshes::parts`, for the draw-time body filter.
    part: usize,
}

/// GPU state of a scene: the shader program and the uploaded meshes.
#[derive(Default)]
pub struct Gpu {
    program: Option<glow::Program>,
    /// Shader compilation failed: the scene stays empty (the editor shows the painted view then).
    failed: bool,
    meshes: Vec<GpuMesh>,
    uploaded: Option<u64>,
}

/// The egui shape that draws `scene` from `cam` into `rect` (the viewport of the 3D view).
pub fn shape(scene: &SharedScene, rect: egui::Rect, cam: Camera) -> egui::Shape {
    let scene: SharedScene = Arc::clone(scene);
    let cb = egui_glow::CallbackFn::new(move |info, painter| {
        if let Ok(mut s) = scene.lock() {
            s.paint(painter.gl(), &info, &cam);
        }
    });
    egui::Shape::Callback(egui::PaintCallback { rect, callback: Arc::new(cb) })
}

impl Scene {
    /// Draws the scene inside the paint callback (GL context is current).
    fn paint(&mut self, gl: &glow::Context, info: &egui::PaintCallbackInfo, cam: &Camera) {
        let highlight = self.highlight.clone();
        self.gpu.paint(gl, info, &self.board, highlight.as_deref(), cam);
    }
}

impl Gpu {
    fn paint(&mut self, gl: &glow::Context, info: &egui::PaintCallbackInfo, board: &BoardMeshes, highlight: Option<&str>, cam: &Camera) {
        let vp = info.viewport_in_pixels();
        if vp.width_px <= 0 || vp.height_px <= 0 {
            return;
        }
        unsafe {
            if self.program.is_none() && !self.failed {
                match compile(gl) {
                    Ok(p) => self.program = Some(p),
                    Err(e) => {
                        eprintln!("3D view: {e}");
                        self.failed = true;
                    }
                }
            }
            let Some(program) = self.program else { return };
            if self.uploaded != Some(board.generation) {
                self.upload(gl, board);
            }

            // Only the viewport rectangle is cleared and drawn into.
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
            gl.depth_mask(true);
            gl.clear_color(BG[0], BG[1], BG[2], BG[3]);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            // The window is transparent (rounded corners): the clear leaves alpha 1, and the meshes
            // must not lower it, or the desktop shows through translucent bodies and the mask.
            gl.color_mask(true, true, true, false);

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.disable(glow::CULL_FACE);
            gl.use_program(Some(program));
            let aspect = vp.width_px as f32 / vp.height_px as f32;
            let vp_loc = gl.get_uniform_location(program, "u_view_proj");
            gl.uniform_matrix_4_f32_slice(vp_loc.as_ref(), false, &cam.view_proj(aspect));
            let light = cam.light_dir();
            let light_loc = gl.get_uniform_location(program, "u_light");
            gl.uniform_3_f32(light_loc.as_ref(), light[0], light[1], light[2]);
            let color_loc = gl.get_uniform_location(program, "u_color");
            let model_loc = gl.get_uniform_location(program, "u_model");
            const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

            let hl = highlight.unwrap_or("");
            let colour_of = |m: &GpuMesh| {
                let mut c = m.color;
                if !hl.is_empty() && m.designator == hl {
                    let (t, k) = HIGHLIGHT;
                    for i in 0..3 {
                        c[i] = c[i] * (1.0 - k) + t[i] * k;
                    }
                }
                c
            };
            // Opaque first (depth written), then transparent back to front-agnostic with blending.
            gl.disable(glow::BLEND);
            for pass_transparent in [false, true] {
                if pass_transparent {
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                    gl.depth_mask(false);
                }
                for m in self.meshes.iter().filter(|m| m.transparent == pass_transparent && !board.part_hidden(m.part)) {
                    let c = colour_of(m);
                    gl.uniform_4_f32(color_loc.as_ref(), c[0], c[1], c[2], c[3]);
                    gl.uniform_matrix_4_f32_slice(model_loc.as_ref(), false, board.transforms.get(m.part).unwrap_or(&IDENTITY));
                    gl.bind_vertex_array(Some(m.vao));
                    gl.draw_elements(glow::TRIANGLES, m.count, glow::UNSIGNED_INT, 0);
                }
            }
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(true);
            gl.disable(glow::DEPTH_TEST);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    /// Replaces the GPU copies of the meshes with those of `board`.
    unsafe fn upload(&mut self, gl: &glow::Context, board: &BoardMeshes) {
        for m in self.meshes.drain(..) {
            gl.delete_vertex_array(m.vao);
            gl.delete_buffer(m.vbo);
            gl.delete_buffer(m.ebo);
        }
        for (idx, part) in board.parts.iter().enumerate() {
            let mesh = &part.mesh;
            if mesh.triangle_count() == 0 || mesh.normals.len() != mesh.positions.len() {
                continue;
            }
            let mut verts = Vec::with_capacity(mesh.positions.len() * 6);
            for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
                verts.extend_from_slice(p);
                verts.extend_from_slice(n);
            }
            let vbytes: Vec<u8> = verts.iter().flat_map(|f| f.to_ne_bytes()).collect();
            let ibytes: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_ne_bytes()).collect();
            let (Ok(vao), Ok(vbo), Ok(ebo)) = (gl.create_vertex_array(), gl.create_buffer(), gl.create_buffer()) else {
                continue;
            };
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &vbytes, glow::STATIC_DRAW);
            let stride = 6 * 4;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 3 * 4);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &ibytes, glow::STATIC_DRAW);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            let c = mesh.color;
            self.meshes.push(GpuMesh {
                vao,
                vbo,
                ebo,
                count: mesh.indices.len() as i32,
                color: [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, c[3] as f32 / 255.0],
                designator: designator_of(&part.name).to_string(),
                transparent: c[3] < 255,
                part: idx,
            });
        }
        self.uploaded = Some(board.generation);
    }
}

/// Compiles and links the shader program (GLSL 1.40 or newer; older contexts are refused).
unsafe fn compile(gl: &glow::Context) -> Result<glow::Program, String> {
    let ver = egui_glow::ShaderVersion::get(gl);
    if !ver.is_new_shader_interface() {
        return Err("the GL context is too old for the 3D shaders".into());
    }
    let decl = ver.version_declaration();
    let prec = if ver.is_embedded() { "precision mediump float;\n" } else { "" };
    let vs = format!("{decl}{VERT_BODY}");
    let fs = format!("{decl}{prec}{FRAG_BODY}");
    let program = gl.create_program()?;
    let mut shaders = vec![];
    for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
        let sh = gl.create_shader(kind)?;
        gl.shader_source(sh, &src);
        gl.compile_shader(sh);
        if !gl.get_shader_compile_status(sh) {
            let log = gl.get_shader_info_log(sh);
            gl.delete_shader(sh);
            return Err(format!("shader compile failed: {log}"));
        }
        gl.attach_shader(program, sh);
        shaders.push(sh);
    }
    gl.bind_attrib_location(program, 0, "a_pos");
    gl.bind_attrib_location(program, 1, "a_normal");
    gl.link_program(program);
    for sh in shaders {
        gl.detach_shader(program, sh);
        gl.delete_shader(sh);
    }
    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(format!("shader link failed: {log}"));
    }
    Ok(program)
}
