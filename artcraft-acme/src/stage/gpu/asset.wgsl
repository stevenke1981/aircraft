struct Scene {
  view_projection: mat4x4<f32>,
  eye: vec4f,
  grid: vec4f,
  major_grid: vec4f,
  outline: vec4f,
};

struct Material {
  base_color: vec4f,
  // glTF metallic, roughness, normal scale, and alpha cutoff (-1 for opaque).
  surface: vec4f,
  // Double-sided and normal-map-present flags.
  flags: vec4f,
};

@group(0) @binding(0) var<uniform> scene: Scene;
@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var material_sampler: sampler;
@group(1) @binding(2) var base_map: texture_2d<f32>;
@group(1) @binding(3) var surface_map: texture_2d<f32>;
@group(1) @binding(4) var normal_map: texture_2d<f32>;

struct AssetInput {
  @location(0) position: vec3f,
  @location(1) normal: vec3f,
  @location(2) uv: vec2f,
  @location(3) tangent: vec4f,
  @location(4) world_x: vec4f,
  @location(5) world_y: vec4f,
  @location(6) world_z: vec4f,
  @location(7) world_origin: vec4f,
  @location(8) normal_x: vec3f,
  @location(9) normal_y: vec3f,
  @location(10) normal_z: vec3f,
  @location(11) base_override: vec4f,
  @location(12) options: vec3f,
};

struct AssetVaryings {
  @builtin(position) position: vec4f,
  @location(0) world_position: vec3f,
  @location(1) normal: vec3f,
  @location(2) uv: vec2f,
  @location(3) tangent: vec4f,
  @location(4) @interpolate(flat) base_override: vec4f,
  @location(5) @interpolate(flat) options: vec3f,
};

@vertex
fn asset_vertex(input: AssetInput) -> AssetVaryings {
  let model = mat4x4<f32>(input.world_x, input.world_y, input.world_z, input.world_origin);
  let normal_matrix = mat3x3<f32>(input.normal_x, input.normal_y, input.normal_z);
  let world = model * vec4f(input.position, 1.0);
  let tangent = model * vec4f(input.tangent.xyz, 0.0);
  return AssetVaryings(scene.view_projection * world, world.xyz, normal_matrix * input.normal,
    input.uv, vec4f(tangent.xyz, input.tangent.w * input.options.z), input.base_override, input.options);
}

@fragment
fn asset_lit(input: AssetVaryings, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
  let base = base_color_at(input);
  let surface = textureSample(surface_map, material_sampler, input.uv);
  let normal_sample = textureSample(normal_map, material_sampler, input.uv).xyz;
  let front = front_facing != (input.options.z < 0.0);
  if ((!front && material.flags.x < 0.5) || base.a < material.surface.w) {
    discard;
  }

  let geometric_normal = unit(input.normal);
  let tangent = unit(input.tangent.xyz - geometric_normal * dot(geometric_normal, input.tangent.xyz));
  let bitangent = cross(geometric_normal, tangent) * input.tangent.w;
  let detail = normal_sample * 2.0 - 1.0;
  let perturbed = unit(geometric_normal * detail.z + (tangent * detail.x + bitangent * detail.y) * material.surface.z);
  let material_normal = select(geometric_normal, perturbed, material.flags.y > 0.5);
  let normal = select(-material_normal, material_normal, front);
  let view = unit(scene.eye.xyz - input.world_position);
  let metallic_factor = select(material.surface.x, input.options.x, input.options.x >= 0.0);
  let metallic = clamp(metallic_factor * surface.b, 0.0, 1.0);
  let roughness = clamp(material.surface.y * surface.g, 0.06, 1.0);
  let reflectance = mix(vec3f(0.04), base.rgb, metallic);
  let key = normalize(vec3f(-0.52, 0.78, 0.45));
  let fill = normalize(vec3f(0.57, 0.36, -0.74));
  let ambient = base.rgb * mix(0.29, 0.22, metallic);
  let lit = ambient + direct_light(normal, view, key, base.rgb, reflectance, metallic, roughness) * 2.65
    + direct_light(normal, view, fill, base.rgb, reflectance, metallic, roughness) * 1.10;
  return vec4f(lit, 1.0);
}

@fragment
fn asset_mask(input: AssetVaryings, @builtin(front_facing) front_facing: bool) -> @location(0) vec4f {
  let base = base_color_at(input);
  let front = front_facing != (input.options.z < 0.0);
  if ((!front && material.flags.x < 0.5) || base.a < material.surface.w) {
    discard;
  }
  return vec4f(1.0);
}

fn base_color_at(input: AssetVaryings) -> vec4f {
  let rgb = select(material.base_color.rgb, input.base_override.rgb, input.options.y > 0.5);
  let factor = vec4f(rgb, material.base_color.a);
  return factor * textureSample(base_map, material_sampler, input.uv);
}

fn unit(v: vec3f) -> vec3f {
  return v * inverseSqrt(max(dot(v, v), 1.0e-20));
}

fn direct_light(
  normal: vec3f, view: vec3f, light: vec3f, base: vec3f, reflectance: vec3f, metallic: f32, roughness: f32,
) -> vec3f {
  let half_direction = unit(view + light);
  let no_l = max(dot(normal, light), 0.0);
  let no_v = max(dot(normal, view), 0.0);
  let no_h = max(dot(normal, half_direction), 0.0);
  let vo_h = max(dot(view, half_direction), 0.0);
  let roughness2 = roughness * roughness;
  let alpha2 = roughness2 * roughness2;
  let denominator = no_h * no_h * (alpha2 - 1.0) + 1.0;
  let distribution = alpha2 / max(3.14159265 * denominator * denominator, 1.0e-6);
  let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
  let visibility = (no_l / mix(no_l, 1.0, k)) * (no_v / mix(no_v, 1.0, k));
  let fresnel = reflectance + (vec3f(1.0) - reflectance) * pow(1.0 - vo_h, 5.0);
  let specular = fresnel * distribution * visibility / max(4.0 * no_l * no_v, 1.0e-5);
  let diffuse = (vec3f(1.0) - fresnel) * (1.0 - metallic) * base / 3.14159265;
  return (diffuse + specular) * no_l;
}
