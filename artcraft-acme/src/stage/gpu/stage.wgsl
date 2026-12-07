struct Scene {
  view_projection: mat4x4<f32>,
  eye: vec4f,
  grid: vec4f,
  major_grid: vec4f,
  outline: vec4f,
};

@group(0) @binding(0) var<uniform> scene: Scene;
@group(1) @binding(0) var selection: texture_2d<f32>;

struct MeshIn {
  @location(0) position: vec3f,
  @location(1) normal: vec3f,
  @location(2) world_x: vec4f,
  @location(3) world_y: vec4f,
  @location(4) world_z: vec4f,
  @location(5) world_origin: vec4f,
  @location(6) normal_x: vec3f,
  @location(7) normal_y: vec3f,
  @location(8) normal_z: vec3f,
  @location(9) color: vec4f,
};

struct MeshOut {
  @builtin(position) position: vec4f,
  @location(0) world_position: vec3f,
  @location(1) normal: vec3f,
  @location(2) color: vec4f,
};

@vertex
fn mesh_vertex(input: MeshIn) -> MeshOut {
  let model = mat4x4<f32>(input.world_x, input.world_y, input.world_z, input.world_origin);
  let normal_matrix = mat3x3<f32>(input.normal_x, input.normal_y, input.normal_z);
  let world = model * vec4f(input.position, 1.0);
  return MeshOut(scene.view_projection * world, world.xyz, normal_matrix * input.normal, input.color);
}

@fragment
fn lit_fragment(input: MeshOut) -> @location(0) vec4f {
  let view = unit(scene.eye.xyz - input.world_position);
  let outer_normal = unit(input.normal);
  let normal = select(-outer_normal, outer_normal, dot(outer_normal, view) >= 0.0);
  let key = normalize(vec3f(-0.52, 0.78, 0.45));
  let fill = normalize(vec3f(0.57, 0.36, -0.74));
  let diffuse = 0.40 + 0.55 * max(dot(normal, key), 0.0) + 0.20 * max(dot(normal, fill), 0.0);
  let highlight = 0.10 * pow(max(dot(normal, unit(view + key)), 0.0), 30.0);
  return vec4f(input.color.rgb * diffuse + vec3f(highlight), input.color.a);
}

fn unit(v: vec3f) -> vec3f {
  return v * inverseSqrt(max(dot(v, v), 1.0e-20));
}

@fragment
fn mask_fragment() -> @location(0) vec4f {
  return vec4f(1.0);
}

struct GridOut {
  @builtin(position) position: vec4f,
  @location(0) world_position: vec3f,
};

@vertex
fn grid_vertex(@builtin(vertex_index) index: u32) -> GridOut {
  let corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
  );
  let center = floor(scene.eye.xz / 10.0) * 10.0;
  let xz = center + corners[index] * 160.0;
  let world_position = vec3f(xz.x, -0.002, xz.y);
  return GridOut(scene.view_projection * vec4f(world_position, 1.0), world_position);
}

@fragment
fn grid_fragment(input: GridOut) -> @location(0) vec4f {
  let to_eye = scene.eye.xyz - input.world_position;
  let eye_distance = max(length(to_eye), 0.0001);
  let distance_fade = 1.0 - smoothstep(12.0, 85.0, eye_distance);
  let horizon_fade = mix(0.10, 1.0, smoothstep(0.035, 0.28, abs(to_eye.y) / eye_distance));
  let major = scene.major_grid.a * grid_line(input.world_position.xz / 5.0, 1.20);
  let minor = scene.grid.a * grid_line(input.world_position.xz, 0.86) * (1.0 - major);
  let alpha = major + minor;
  let color = (scene.major_grid.rgb * major + scene.grid.rgb * minor) / max(alpha, 0.0001);
  return vec4f(color, alpha * distance_fade * horizon_fade);
}

fn grid_line(cell: vec2f, width: f32) -> f32 {
  let cell_per_pixel = max(fwidth(cell), vec2f(0.0001));
  let line_distance = abs(fract(cell - 0.5) - 0.5) / cell_per_pixel;
  let nearest = min(line_distance.x, line_distance.y);
  let sharpness = 1.0 - smoothstep(0.24, 0.75, max(cell_per_pixel.x, cell_per_pixel.y));
  return (1.0 - smoothstep(0.0, width, nearest)) * sharpness;
}

@vertex
fn outline_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  let corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}

@fragment
fn outline_fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let pixel = vec2i(position.xy);
  let extent = vec2i(textureDimensions(selection));
  let offsets = array<vec2i, 8>(
    vec2i(-2, 0), vec2i(2, 0), vec2i(0, -2), vec2i(0, 2),
    vec2i(-1, -1), vec2i(-1, 1), vec2i(1, -1), vec2i(1, 1),
  );
  let center = textureLoad(selection, pixel, 0).r;
  var coverage = 0.0;
  for (var i = 0u; i < 8u; i++) {
    let sample_position = clamp(pixel + offsets[i], vec2i(0), extent - vec2i(1));
    coverage = max(coverage, textureLoad(selection, sample_position, 0).r);
  }
  return vec4f(scene.outline.rgb, scene.outline.a * max(coverage - center, 0.0));
}

struct OverlayOut {
  @builtin(position) position: vec4f,
  @location(0) color: vec4f,
};

@vertex
fn overlay_vertex(@location(0) position: vec2f, @location(1) color: vec4f) -> OverlayOut {
  return OverlayOut(vec4f(position, 0.0, 1.0), color);
}

@fragment
fn overlay_fragment(input: OverlayOut) -> @location(0) vec4f {
  return input.color;
}
