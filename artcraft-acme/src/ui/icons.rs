use std::io::Cursor;

use acme_core::{Color, ImageKey, Logical, Painter, Point, Rect, Rgba8Image};
use acme_ui::painter_bridge::theme_color;
use anyhow::{Context, Result, ensure};

use crate::theme as t;

const MARK: &[u8] = include_bytes!("../../../crates/desktop/artcraft/icons/32x32.png");
const VIEWBOX: f32 = 16.0;

pub(crate) struct Icons {
  mark: Rgba8Image,
}

impl Icons {
  pub fn new() -> Result<Self> {
    let mut decoder = png::Decoder::new(Cursor::new(MARK));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().context("read the ArtCraft icon")?;
    let len = reader.output_buffer_size().context("ArtCraft icon dimensions are too large")?;
    let mut data = vec![0; len];
    let output = reader.next_frame(&mut data).context("decode the ArtCraft icon")?;
    ensure!(output.color_type == png::ColorType::Rgba, "ArtCraft icon must decode to RGBA");
    data.truncate(output.buffer_size());
    let mark = Rgba8Image::new(ImageKey::new(0), 0, output.width, output.height, data)?;
    Ok(Self { mark })
  }

  pub fn paint(&self, painter: &mut Painter<'_>, name: &str, rect: Rect<Logical>, ink: Color) {
    if name == "artcraft" {
      painter.image(rect, self.mark.clone());
      return;
    }
    let point = |x, y| {
      Point::new(
        rect.origin.x.get() + x * rect.size.width.get() / VIEWBOX,
        rect.origin.y.get() + y * rect.size.height.get() / VIEWBOX,
      )
    };
    let mut path = |vertices: &[(f32, f32)]| {
      for segment in vertices.windows(2) {
        let (x, y) = segment[0];
        let (next_x, next_y) = segment[1];
        painter.line(point(x, y), point(next_x, next_y), t::ICON_STROKE, ink);
      }
    };
    let square = &[(2.0, 2.0), (14.0, 2.0), (14.0, 14.0), (2.0, 14.0), (2.0, 2.0)];
    match name {
      "home" => {
        path(&[(1.5, 7.0), (8.0, 1.5), (14.5, 7.0)]);
        path(&[(3.0, 6.0), (3.0, 14.5), (13.0, 14.5), (13.0, 6.0)]);
        path(&[(6.7, 14.0), (6.7, 10.5), (9.3, 10.5), (9.3, 14.0)]);
      },
      "sidebar" => {
        path(square);
        path(&[(6.0, 2.0), (6.0, 14.0)]);
      },
      "image" => {
        path(square);
        path(&[(2.5, 12.5), (6.2, 8.7), (9.2, 11.4), (12.0, 8.8), (14.0, 10.6)]);
        painter.circle(point(6.0, 5.2), t::LINE_W, ink);
      },
      "video" => {
        path(&[(1.5, 4.0), (10.0, 4.0), (10.0, 12.0), (1.5, 12.0), (1.5, 4.0)]);
        path(&[(10.0, 7.0), (14.5, 4.5), (14.5, 11.5), (10.0, 9.0)]);
      },
      "music" => {
        path(&[(6.1, 12.0), (6.1, 3.5), (13.4, 2.0), (13.4, 10.2)]);
        painter.circle(point(4.4, 12.5), t::FOCUS_W, ink);
        painter.circle(point(11.7, 10.7), t::FOCUS_W, ink);
      },
      "box" => {
        path(&[(8.0, 1.0), (14.0, 4.6), (14.0, 11.4), (8.0, 15.0), (2.0, 11.4), (2.0, 4.6), (8.0, 1.0)]);
        path(&[(2.0, 4.6), (8.0, 8.2), (14.0, 4.6)]);
        path(&[(8.0, 8.2), (8.0, 15.0)]);
      },
      "globe" => {
        path(&[(1.5, 8.0), (14.5, 8.0)]);
        path(&[(8.0, 1.5), (5.5, 5.5), (5.5, 10.5), (8.0, 14.5), (10.5, 10.5), (10.5, 5.5), (8.0, 1.5)]);
        painter.circle_outline(
          point(8.0, 8.0),
          rect.size.width.get() * 0.4,
          t::ICON_STROKE,
          theme_color(t::CLEAR),
          ink,
        );
      },
      "pencil" | "wand" => {
        path(&[(2.0, 14.0), (3.3, 10.0), (12.0, 1.7), (14.2, 4.0), (5.6, 12.6), (2.0, 14.0)]);
        path(&[(9.6, 4.2), (11.8, 6.2)]);
        if name == "wand" {
          path(&[(12.0, 11.0), (12.0, 15.0)]);
          path(&[(10.0, 13.0), (14.0, 13.0)]);
        }
      },
      "film" => {
        path(square);
        path(&[(5.4, 2.0), (5.4, 14.0)]);
        path(&[(10.6, 2.0), (10.6, 14.0)]);
        path(&[(2.0, 8.0), (14.0, 8.0)]);
      },
      "library" => {
        path(&[(3.0, 2.0), (3.0, 14.0)]);
        path(&[(7.0, 2.0), (7.0, 14.0)]);
        path(&[(10.5, 2.3), (14.0, 13.5)]);
      },
      "play" => path(&[(5.0, 2.5), (13.0, 8.0), (5.0, 13.5), (5.0, 2.5)]),
      "external" => {
        path(&[(8.0, 3.0), (3.0, 3.0), (3.0, 13.0), (13.0, 13.0), (13.0, 8.0)]);
        path(&[(9.0, 2.0), (14.0, 2.0), (14.0, 7.0)]);
        path(&[(7.0, 9.0), (14.0, 2.0)]);
      },
      "user" => {
        path(&[(2.4, 14.0), (3.5, 10.7), (5.5, 9.2), (10.5, 9.2), (12.5, 10.7), (13.6, 14.0)]);
        painter.circle_outline(
          point(8.0, 4.5),
          rect.size.width.get() * 0.16,
          t::ICON_STROKE,
          theme_color(t::CLEAR),
          ink,
        );
      },
      "login" => {
        path(&[(8.0, 2.0), (13.5, 2.0), (13.5, 14.0), (8.0, 14.0)]);
        path(&[(1.5, 8.0), (9.5, 8.0)]);
        path(&[(6.5, 5.0), (9.5, 8.0), (6.5, 11.0)]);
      },
      "minimize" => path(&[(3.5, 9.3), (12.5, 9.3)]),
      "minus" => path(&[(3.5, 8.0), (12.5, 8.0)]),
      "plus" => {
        path(&[(3.5, 8.0), (12.5, 8.0)]);
        path(&[(8.0, 3.5), (8.0, 12.5)]);
      },
      "maximize" => path(&[(3.5, 3.5), (12.5, 3.5), (12.5, 12.5), (3.5, 12.5), (3.5, 3.5)]),
      "restore" => {
        path(&[(4.5, 6.0), (10.0, 6.0), (10.0, 12.5), (3.5, 12.5), (3.5, 6.0), (4.5, 6.0)]);
        path(&[(6.0, 4.0), (6.0, 3.5), (12.5, 3.5), (12.5, 10.0), (11.8, 10.0)]);
      },
      "close" => {
        path(&[(3.8, 3.8), (12.2, 12.2)]);
        path(&[(12.2, 3.8), (3.8, 12.2)]);
      },
      "grid" => {
        path(square);
        path(&[(2.0, 8.0), (14.0, 8.0)]);
        path(&[(8.0, 2.0), (8.0, 14.0)]);
      },
      "list" => {
        for y in [4.0, 8.0, 12.0] {
          path(&[(3.0, y), (13.0, y)]);
        }
      },
      "check" => path(&[(3.1, 8.2), (6.2, 11.2), (13.0, 4.2)]),
      "select" => {
        path(square);
        path(&[(5.0, 8.0), (7.0, 10.0), (11.0, 5.8)]);
      },
      "spark" => {
        path(&[
          (8.0, 1.0),
          (10.0, 6.0),
          (15.0, 8.0),
          (10.0, 10.0),
          (8.0, 15.0),
          (6.0, 10.0),
          (1.0, 8.0),
          (6.0, 6.0),
          (8.0, 1.0),
        ]);
      },
      "layers" => {
        path(&[(1.5, 5.1), (8.0, 1.9), (14.5, 5.1), (8.0, 8.3), (1.5, 5.1)]);
        path(&[(1.5, 8.5), (8.0, 11.5), (14.5, 8.5)]);
        path(&[(1.5, 11.7), (8.0, 14.7), (14.5, 11.7)]);
      },
      "aspect" => path(&[(1.5, 4.0), (14.5, 4.0), (14.5, 12.0), (1.5, 12.0), (1.5, 4.0)]),
      "resolution" => {
        path(&[(6.3, 2.5), (2.5, 2.5), (2.5, 6.3)]);
        path(&[(9.7, 2.5), (13.5, 2.5), (13.5, 6.3)]);
        path(&[(2.5, 9.7), (2.5, 13.5), (6.3, 13.5)]);
        path(&[(9.7, 13.5), (13.5, 13.5), (13.5, 9.7)]);
      },
      "format" => {
        path(&[(4.0, 1.5), (10.0, 1.5), (13.0, 4.5), (13.0, 14.5), (4.0, 14.5), (4.0, 1.5)]);
        path(&[(10.0, 1.5), (10.0, 4.5), (13.0, 4.5)]);
      },
      "down" => path(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)]),
      _ => {},
    }
  }
}
