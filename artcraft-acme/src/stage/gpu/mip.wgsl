@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

struct Varyings {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn mip_vertex(@builtin(vertex_index) index: u32) -> Varyings {
  let vertices = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let clip = vertices[index];
  return Varyings(vec4f(clip, 0.0, 1.0), clip * vec2f(0.5, -0.5) + vec2f(0.5));
}

@fragment
fn mip_fragment(input: Varyings) -> @location(0) vec4f {
  return textureSampleLevel(source_texture, source_sampler, input.uv, 0.0);
}
