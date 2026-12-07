use gltf::accessor::sparse::IndexType;
use gltf::accessor::Dimensions;
use gltf::json::Root;
use gltf::{Document, buffer};

use super::{AssetError, MAX_GLB_BYTES, MAX_PRIMITIVES, MAX_VERTICES, invalid, limit, unsupported};

const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 8192;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 128;
const MAX_IMAGES: usize = 128;
const MAX_SPARSE_VALUES: usize = 3 * MAX_VERTICES;
const MAX_COMPRESSED_TEXTURE_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn read(bytes: &[u8]) -> Result<(Document, &[u8]), AssetError> {
  limit(bytes.len(), MAX_GLB_BYTES, "file bytes")?;
  let (header, payload) = bytes.split_first_chunk::<12>().ok_or_else(|| invalid("The GLB header is incomplete."))?;
  if header[..4] != *b"glTF" {
    return Err(unsupported("Select a binary .glb, with its geometry and textures embedded."));
  }
  if read_u32(&header[4..8])? != 2 {
    return Err(unsupported("Only GLB 2.0 is supported."));
  }
  if read_u32(&header[8..])? as usize != bytes.len() {
    return Err(invalid("The GLB header length does not match the file."));
  }
  let (json, payload) = chunk(payload, b"JSON", MAX_JSON_BYTES, "JSON bytes")?;
  let (binary, trailing) = chunk(payload, b"BIN\0", MAX_GLB_BYTES, "binary bytes")?;
  if !trailing.is_empty() {
    return Err(unsupported("Additional GLB chunks are not supported."));
  }

  let root: Root = serde_json::from_slice(json).map_err(|error| invalid(format!("GLB JSON. {error}")))?;
  preflight(&root, binary.len())?;
  let data = binary
    .get(..root.buffers[0].byte_length.0 as usize)
    .ok_or_else(|| invalid("The embedded buffer is truncated."))?;
  let document = Document::from_json(root).map_err(document_error)?;
  validate_accessors(&document, data)?;
  Ok((document, data))
}

fn chunk<'a>(
  bytes: &'a [u8],
  tag: &[u8; 4],
  maximum: usize,
  resource: &'static str,
) -> Result<(&'a [u8], &'a [u8]), AssetError> {
  let (header, data) = bytes.split_first_chunk::<8>().ok_or_else(|| invalid("A GLB chunk header is missing."))?;
  let size = read_u32(&header[..4])? as usize;
  limit(size, maximum, resource)?;
  if &header[4..] != tag || size == 0 || !size.is_multiple_of(4) {
    return Err(invalid("Expected aligned JSON and BIN chunks in that order."));
  }
  data.split_at_checked(size).ok_or_else(|| invalid("A GLB chunk extends beyond the file."))
}

fn read_u32(bytes: &[u8]) -> Result<u32, AssetError> {
  let word = bytes.try_into().map_err(|_| invalid("An unsigned 32-bit field is incomplete."))?;
  Ok(u32::from_le_bytes(word))
}

fn preflight(root: &Root, binary_len: usize) -> Result<(), AssetError> {
  if root.asset.version != "2.0" || root.asset.min_version.as_deref().is_some_and(|version| version != "2.0") {
    return Err(unsupported("The model must target glTF 2.0."));
  }
  if let Some(extension) = root.extensions_required.first().or_else(|| root.extensions_used.first()) {
    return Err(unsupported(format!(
      "The model declares glTF extension {:?}.",
      extension.chars().take(96).collect::<String>()
    )));
  }
  if !root.skins.is_empty() || !root.animations.is_empty() || root.nodes.iter().any(|node| node.skin.is_some()) {
    return Err(unsupported("Skinned and animated models are not supported."));
  }
  for (count, maximum, resource) in [
    (root.nodes.len(), MAX_NODES, "nodes"),
    (root.scenes.len(), MAX_IMAGES, "scenes"),
    (root.meshes.len(), MAX_PRIMITIVES, "meshes"),
    (root.meshes.iter().map(|mesh| mesh.primitives.len()).sum(), MAX_PRIMITIVES, "mesh primitives"),
    (root.accessors.len(), MAX_ENTRIES, "accessors"),
    (root.buffer_views.len(), MAX_ENTRIES, "buffer views"),
    (root.images.len(), MAX_IMAGES, "embedded images"),
    (root.textures.len(), MAX_ENTRIES, "textures"),
    (root.materials.len(), MAX_PRIMITIVES, "materials"),
  ] {
    limit(count, maximum, resource)?;
  }
  if root.buffers.len() != 1 || root.buffers.iter().any(|buffer| buffer.uri.is_some()) {
    return Err(unsupported("Use one embedded binary buffer and no buffer URIs."));
  }
  let length = root.buffers[0].byte_length.0;
  if length == 0 || length > binary_len as u64 || (binary_len as u64) - length > 3 {
    return Err(invalid("The binary chunk and declared buffer length do not agree."));
  }
  for (index, view) in root.buffer_views.iter().enumerate() {
    let start = view.byte_offset.unwrap_or_default().0;
    if view.byte_length.0 == 0 || start.checked_add(view.byte_length.0).is_none_or(|end| end > length) {
      return Err(invalid(format!("Buffer view {index} lies outside the embedded buffer.")));
    }
    if view.byte_stride.is_some_and(|stride| !(4..=252).contains(&stride.0) || !stride.0.is_multiple_of(4)) {
      return Err(invalid(format!("Buffer view {index} has an invalid byte stride.")));
    }
  }
  let mut compressed_texture_bytes = 0u64;
  for (index, image) in root.images.iter().enumerate() {
    if image.uri.is_some() {
      return Err(unsupported(format!("Image {index} uses a URI. Embed the texture in the GLB.")));
    }
    let Some(view) = image.buffer_view.and_then(|view| root.buffer_views.get(view.value())) else {
      return Err(invalid(format!("Image {index} has no embedded buffer view.")));
    };
    if view.byte_stride.is_some() || image.mime_type.is_none() {
      return Err(invalid(format!("Image {index} has no tightly packed buffer view and MIME type.")));
    }
    // Multiple image records may alias one compressed byte range. Charge each record before decode.
    compressed_texture_bytes += view.byte_length.0;
    if compressed_texture_bytes > MAX_COMPRESSED_TEXTURE_BYTES as u64 {
      return Err(AssetError::TooLarge {
        resource: "compressed image bytes across image records",
        limit: MAX_COMPRESSED_TEXTURE_BYTES,
      });
    }
  }
  for primitive in root.meshes.iter().flat_map(|mesh| &mesh.primitives) {
    // gltf-json's position validation accesses this reference directly.
    if primitive.attributes.values().any(|accessor| accessor.value() >= root.accessors.len()) {
      return Err(invalid("A mesh references a missing vertex accessor."));
    }
    if primitive.targets.as_ref().is_some_and(|targets| !targets.is_empty()) {
      return Err(unsupported("Morph targets are not supported."));
    }
  }
  validate_graph(root)
}

fn validate_graph(root: &Root) -> Result<(), AssetError> {
  let mut parents = vec![None; root.nodes.len()];
  for (index, node) in root.nodes.iter().enumerate() {
    if node.matrix.is_some() && (node.rotation.is_some() || node.scale.is_some() || node.translation.is_some()) {
      return Err(invalid(format!("Node {index} has both a matrix and a TRS transform.")));
    }
    for child in node.children.iter().flatten() {
      let parent = parents.get_mut(child.value()).ok_or_else(|| invalid("A node references a missing child."))?;
      if parent.replace(index).is_some() {
        return Err(invalid("A node appears under more than one parent or was listed twice."));
      }
    }
  }
  for index in 0..root.nodes.len() {
    let mut ancestor = parents[index];
    let mut depth = 0;
    while let Some(parent) = ancestor {
      depth += 1;
      if parent == index {
        return Err(invalid("The node hierarchy contains a cycle."));
      }
      limit(depth, MAX_DEPTH, "node hierarchy depth")?;
      ancestor = parents[parent];
    }
  }
  for scene in &root.scenes {
    let mut seen = vec![false; root.nodes.len()];
    for root in &scene.nodes {
      if parents.get(root.value()) != Some(&None) || seen[root.value()] {
        return Err(invalid("A scene lists a missing, duplicate, or non-root node."));
      }
      seen[root.value()] = true;
    }
  }
  Ok(())
}

fn validate_accessors(document: &Document, data: &[u8]) -> Result<(), AssetError> {
  let mut total_sparse_values = 0;
  for accessor in document.accessors() {
    let index = accessor.index();
    let count = accessor.count();
    limit(count, MAX_VERTICES, "elements per accessor")?;
    if count == 0 {
      return Err(invalid(format!("Accessor {index} has no elements.")));
    }
    let component = accessor.data_type().size();
    let layout = element_layout(accessor.dimensions(), component, accessor.size());
    if let Some(view) = accessor.view() {
      let stride = view.stride().unwrap_or(layout.0);
      checked_span(&view, accessor.offset(), count, stride, layout.1, component, index)?;
    } else if accessor.offset() != 0 {
      return Err(invalid(format!("Accessor {index} has an offset leaving an implicit buffer.")));
    }

    if let Some(sparse) = accessor.sparse() {
      let sparse_count = sparse.count();
      if sparse_count == 0 || sparse_count > count {
        return Err(invalid(format!("Accessor {index} has an invalid sparse count.")));
      }
      total_sparse_values += sparse_count;
      limit(total_sparse_values, MAX_SPARSE_VALUES, "sparse accessor elements")?;
      let values = sparse.values();
      let indices = sparse.indices();
      let values_view = values.view();
      let indices_view = indices.view();
      if values_view.stride().is_some()
        || indices_view.stride().is_some()
        || values_view.target().is_some()
        || indices_view.target().is_some()
      {
        return Err(invalid(format!("Accessor {index} has an interleaved or targeted sparse buffer view.")));
      }
      checked_span(&values_view, values.offset(), sparse_count, layout.0, layout.1, component, index)?;
      let index_size = indices.index_type().size();
      checked_span(&indices_view, indices.offset(), sparse_count, index_size, index_size, index_size, index)?;
      let start = indices_view.offset() + indices.offset();
      let end = start + sparse_count * index_size;
      let values = data.get(start..end).ok_or_else(|| invalid("Sparse indices leave the binary buffer."))?;
      let mut previous = None;
      for value in values.chunks_exact(index_size) {
        let current = sparse_index(value, indices.index_type())?;
        if current >= count || previous.is_some_and(|old| old >= current) {
          return Err(invalid(format!("Accessor {index} has unordered or out-of-range sparse indices.")));
        }
        previous = Some(current);
      }
    }
  }
  Ok(())
}

fn element_layout(dimensions: Dimensions, component: usize, size: usize) -> (usize, usize) {
  let columns = match dimensions {
    Dimensions::Mat2 => 2,
    Dimensions::Mat3 => 3,
    Dimensions::Mat4 => 4,
    _ => return (size, size),
  };
  let column_bytes = columns * component;
  let column_stride = column_bytes.next_multiple_of(4);
  (columns * column_stride, (columns - 1) * column_stride + column_bytes)
}

fn checked_span(
  view: &buffer::View<'_>,
  offset: usize,
  count: usize,
  stride: usize,
  size: usize,
  alignment: usize,
  index: usize,
) -> Result<(), AssetError> {
  let span = (count - 1).checked_mul(stride).and_then(|span| span.checked_add(size));
  let end = span.and_then(|span| offset.checked_add(span));
  if stride < size
    || !stride.is_multiple_of(alignment)
    || !offset.is_multiple_of(alignment)
    || view.offset().checked_add(offset).is_none_or(|start| !start.is_multiple_of(alignment))
    || end.is_none_or(|end| end > view.length())
  {
    return Err(invalid(format!("Accessor {index} has a misaligned or truncated byte range.")));
  }
  Ok(())
}

fn sparse_index(bytes: &[u8], kind: IndexType) -> Result<usize, AssetError> {
  match kind {
    IndexType::U8 => bytes.first().copied().map(usize::from).ok_or_else(|| invalid("Missing sparse index.")),
    IndexType::U16 => bytes
      .try_into()
      .map(u16::from_le_bytes)
      .map(usize::from)
      .map_err(|_| invalid("Truncated sparse index.")),
    IndexType::U32 => read_u32(bytes).map(|index| index as usize),
  }
}

fn document_error(error: gltf::Error) -> AssetError {
  match error {
    gltf::Error::Validation(issues) => {
      let Some((path, error)) = issues.first() else {
        return invalid("The glTF schema could not be validated.");
      };
      invalid(format!("{path} is {error:?}."))
    },
    error => invalid(error.to_string()),
  }
}
