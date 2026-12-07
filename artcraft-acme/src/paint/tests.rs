use super::*;

use image::Rgba;

#[test]
fn one_drag_is_one_history_step_and_leaves_no_gaps() {
  let mut paint = Paint::new().unwrap();
  paint.document = Document::blank((64, 48));
  paint.radius = 3;
  assert!(paint.begin_stroke((4, 17)));
  paint.extend_stroke((27, 17));
  paint.extend_stroke((58, 17));
  paint.finish_stroke();

  let image = paint.document.composite();
  assert!((4..=58).all(|x| image.get_pixel(x, 17)[3] > 0));
  assert_eq!(image.get_pixel(25, 7)[3], 0);
  paint.activate(PaintAction::Undo);
  assert!(!paint.document.has_image());
  paint.activate(PaintAction::Redo);
  assert_eq!(paint.document.composite(), image);
}

#[test]
fn dragging_outside_the_canvas_breaks_the_line_but_keeps_one_history_step() {
  let mut paint = Paint::new().unwrap();
  paint.document = Document::blank((64, 48));
  paint.radius = 2;
  assert!(paint.begin_stroke((7, 9)));
  let bounds = Rect::new(0.0, 0.0, 64.0, 48.0);
  paint.move_pointer(bounds, Point::new(7.0, -3.0));
  paint.move_pointer(bounds, Point::new(54.0, 9.0));
  paint.finish_stroke();

  let image = paint.document.composite();
  assert!(image.get_pixel(7, 9)[3] > 0);
  assert!(image.get_pixel(54, 9)[3] > 0);
  assert_eq!(image.get_pixel(31, 9)[3], 0);
  paint.activate(PaintAction::Undo);
  assert!(!paint.document.has_image());
}

#[test]
fn erasing_upper_layer_reveals_lower_layer_and_orders_are_reversible() {
  let mut paint = Paint::new().unwrap();
  paint.document = Document::blank((32, 32));
  paint.radius = 2;
  paint.activate(PaintAction::Color(Ink::Red));
  paint.activate(PaintAction::Surface);
  let lower = *paint.document.composite().get_pixel(16, 16);

  paint.activate(PaintAction::AddLayer);
  paint.activate(PaintAction::Color(Ink::Blue));
  paint.activate(PaintAction::Surface);
  let upper = *paint.document.composite().get_pixel(16, 16);
  assert_ne!(lower, upper);

  paint.activate(PaintAction::ShiftLayer(-1));
  assert_eq!(*paint.document.composite().get_pixel(16, 16), lower);
  paint.activate(PaintAction::Undo);
  assert_eq!(*paint.document.composite().get_pixel(16, 16), upper);
  paint.activate(PaintAction::Brush(Brush::Erase));
  paint.activate(PaintAction::Surface);
  assert_eq!(*paint.document.composite().get_pixel(16, 16), lower);
  paint.activate(PaintAction::Undo);
  paint.activate(PaintAction::ToggleLayer(1));
  assert_eq!(*paint.document.composite().get_pixel(16, 16), lower);
}

#[test]
fn masked_request_pairs_original_composite_and_same_sized_alpha_selection() {
  let mut document = Document::blank((24, 20));
  document.stroke((3, 4), (21, 4), 2, Brush::Paint, Ink::Green);
  document.stroke((4, 4), (20, 4), 2, Brush::Mask, Ink::Red);
  document.stroke((20, 4), (20, 4), 3, Brush::MaskErase, Ink::Red);
  let composite = document.composite();
  let request = prepare_request(&document, Task::Inpaint, "Restore the masked area".into()).unwrap();
  let image = image::load_from_memory(&request.image_png).unwrap().into_rgba8();
  assert_eq!(image, composite);
  let CanvasKind::Inpaint { mask_png } = request.kind else {
    panic!("expected mask")
  };
  let mask = image::load_from_memory(&mask_png).unwrap().into_rgba8();
  assert_eq!(mask.dimensions(), image.dimensions());
  assert!(mask.get_pixel(8, 4)[3] > 0);
  assert_eq!(mask.get_pixel(20, 4)[3], 0);
  assert_eq!(mask.get_pixel(8, 15)[3], 0);

  let request = prepare_request(&document, Task::Prompted, "Add flowers".into()).unwrap();
  assert!(matches!(request.kind, CanvasKind::Prompted));
}

#[test]
fn opening_into_blank_canvas_changes_size_and_undo_restores_previous_document() {
  let mut paint = Paint::new().unwrap();
  let before = paint.document.size;
  let image = RgbaImage::from_pixel(40, 27, Rgba([64, 128, 90, 255]));
  paint.apply_import(Imported { name: "Landscape.png".into(), image: image.clone(), resized: false });
  assert_eq!(paint.document.size, image.dimensions());
  assert_eq!(paint.document.composite(), image);
  paint.activate(PaintAction::Undo);
  assert_eq!(paint.document.size, before);
  assert!(!paint.document.has_image());
  paint.activate(PaintAction::Redo);
  assert_eq!(paint.document.composite(), image);
}
