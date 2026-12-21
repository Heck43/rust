use std::{
   cell::RefCell,
   io::Cursor,
};

use exports::sunbird::plugin::ui_handler::Event;
use image::{
   ExtendedColorType,
   ImageEncoder,
   Rgba,
   RgbaImage,
   codecs::png::{
      CompressionType,
      FilterType as PngFilterType,
      PngEncoder,
   },
   imageops::FilterType,
};
use sunbird::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   discord_write::{
      Write,
      WriteMethod,
      send as discord_send,
   },
   http::{
      Method,
      Request as HttpRequest,
      fetch,
   },
   json::Value as JsonValue,
   native,
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      insert_composer,
      mount,
      toast,
   },
};

const STICKER_SIZE: u32 = 160;
const MAX_INPUT_BYTES: usize = 20 * 1024 * 1024;

const STICKER_PLUS_SVG: &str =
   r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15.5 3H5a2 2 0 0 0-2 2v14c0 1.1.9 2 2 2h14a2 2 0 0 0 2-2V8.5L15.5 3Z"/><path d="M15 3v6h6"/><path d="M12 12v6"/><path d="M9 15h6"/></svg>"#;

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "radius",
      title = "Corner radius (px)",
      description = "Rounded corners for the 160x160 sticker (0 = square, max 80)",
      default = 20.0
   )]
   radius:       f64,
   #[setting(
      key = "canvasWidth",
      title = "Transparent canvas width (px)",
      description = "320 keeps the visible sticker ~160x160 in Discord Phoenix (160..640)",
      default = 320.0
   )]
   canvas_width: f64,
   #[setting(
      key = "crop",
      title = "Crop to square",
      description = "Fill the 160x160 square instead of preserving aspect ratio",
      default = false
   )]
   crop:         bool,
}

#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   OwnSticker,
   ComposerButton,
}

struct Handles {
   _command: Option<Command>,
   _button:  Option<Node>,
   _mounted: Option<Mounted>,
   lib:      Option<u32>,
}

thread_local! {
   static HANDLES: RefCell<Handles> = const {
      RefCell::new(Handles {
         _command: None,
         _button:  None,
         _mounted: None,
         lib:      None,
      })
   };
}

fn json_escape(s: &str) -> String {
   s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn rounded_alpha(x: u32, y: u32, w: u32, h: u32, r: f32) -> f32 {
   if r <= 0.0 {
      return 1.0;
   }
   let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0);
   let px = x as f32 + 0.5;
   let py = y as f32 + 0.5;

   let dx = if px < r {
      r - px
   } else if px > w as f32 - r {
      px - (w as f32 - r)
   } else {
      0.0
   };
   let dy = if py < r {
      r - py
   } else if py > h as f32 - r {
      py - (h as f32 - r)
   } else {
      0.0
   };
   if dx == 0.0 || dy == 0.0 {
      return 1.0;
   }
   let dist = (dx * dx + dy * dy).sqrt();
   (r - dist + 0.5).clamp(0.0, 1.0)
}

fn render_sticker_png(
   input: &[u8],
   radius: f32,
   canvas_width: u32,
   crop: bool,
) -> Result<Vec<u8>, String> {
   if input.len() > MAX_INPUT_BYTES {
      return Err("Файл слишком большой (максимум 20 МБ).".to_owned());
   }
   let img = image::load_from_memory(input)
      .map_err(|e| format!("Не удалось прочитать картинку: {e}"))?;
   let rgba = img.to_rgba8();
   let (src_w, src_h) = rgba.dimensions();
   if src_w == 0 || src_h == 0 {
      return Err("Пустое изображение.".to_owned());
   }

   let resized: RgbaImage = if crop {
      let scale = (STICKER_SIZE as f32 / src_w as f32).max(STICKER_SIZE as f32 / src_h as f32);
      let crop_w = ((STICKER_SIZE as f32 / scale).round() as u32).clamp(1, src_w);
      let crop_h = ((STICKER_SIZE as f32 / scale).round() as u32).clamp(1, src_h);
      let crop_x = (src_w - crop_w) / 2;
      let crop_y = (src_h - crop_h) / 2;
      let cropped = image::imageops::crop_imm(&rgba, crop_x, crop_y, crop_w, crop_h).to_image();
      // Triangle is ~10x faster than Lanczos3 in WASM and looks crisp at 160x160.
      image::imageops::resize(&cropped, STICKER_SIZE, STICKER_SIZE, FilterType::Triangle)
   } else {
      let scale = (STICKER_SIZE as f32 / src_w as f32).min(STICKER_SIZE as f32 / src_h as f32);
      let draw_w = ((src_w as f32 * scale).round() as u32).max(1);
      let draw_h = ((src_h as f32 * scale).round() as u32).max(1);
      image::imageops::resize(&rgba, draw_w, draw_h, FilterType::Triangle)
   };

   let (dw, dh) = resized.dimensions();
   let canvas_w = canvas_width.max(STICKER_SIZE);
   let canvas_h = STICKER_SIZE;
   let offset_y = (canvas_h - dh) / 2;

   let mut canvas = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba([0, 0, 0, 0]));
   for y in 0..dh {
      for x in 0..dw {
         let mut p = *resized.get_pixel(x, y);
         let mask = rounded_alpha(x, y, dw, dh, radius);
         p[3] = ((p[3] as f32) * mask).round().clamp(0.0, 255.0) as u8;
         canvas.put_pixel(x, offset_y + y, p);
      }
   }

   let mut out = Vec::with_capacity((canvas_w * canvas_h) as usize);
   PngEncoder::new_with_quality(&mut Cursor::new(&mut out), CompressionType::Fast, PngFilterType::NoFilter)
      .write_image(canvas.as_raw(), canvas_w, canvas_h, ExtendedColorType::Rgba8)
      .map_err(|e| format!("Ошибка кодирования PNG: {e}"))?;
   Ok(out)
}

async fn ensure_native() -> Result<u32, String> {
   if let Some(id) = HANDLES.with_borrow(|h| h.lib) {
      return Ok(id);
   }
   let (Some(url), Some(sha256)) = (
      option_env!("OWN_STICKER_NATIVE_WINDOWS_X86_64_URL"),
      option_env!("OWN_STICKER_NATIVE_WINDOWS_X86_64_SHA256"),
   ) else {
      return Err("no native library in this build".to_owned());
   };
   let id = native::load(url.to_owned(), sha256.to_owned()).await?;
   HANDLES.with_borrow_mut(|h| h.lib = Some(id));
   Ok(id)
}

/// Direct 3-step Discord attachment upload (no ImgBB, no API keys, no third-party hosts).
async fn upload_and_send_discord(channel_id: u64, png: Vec<u8>) -> Result<(), String> {
   let file_size = png.len();
   let filename = "sticker.png";

   // Step 1: Request a signed upload slot from Discord.
   let req_body = format!(
      "{{\"files\":[{{\"filename\":\"{filename}\",\"file_size\":{file_size},\"id\":\"1\"}}]}}"
   );
   let slot_resp = discord_send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel_id}/attachments"),
      body:   Some(req_body),
   })
   .await
   .map_err(|e| format!("Ошибка запроса слота загрузки: {e:?}"))?;

   if !(200..300).contains(&slot_resp.status) {
      return Err(format!("Discord attachments HTTP {}", slot_resp.status));
   }

   let parsed = JsonValue::parse(&slot_resp.body)
      .ok_or_else(|| "Некорректный JSON от Discord (/attachments)".to_owned())?;
   let first = parsed
      .get("attachments")
      .and_then(|arr| arr.items().into_iter().next())
      .ok_or_else(|| "Discord не вернул upload_url".to_owned())?;
   let upload_url = first
      .get("upload_url")
      .and_then(|v| v.text())
      .ok_or_else(|| "Отсутствует upload_url".to_owned())?;
   let uploaded_filename = first
      .get("upload_filename")
      .and_then(|v| v.text())
      .ok_or_else(|| "Отсутствует upload_filename".to_owned())?;

   // Step 2: PUT the raw PNG bytes directly to Discord's upload URL.
   let put_resp = fetch(HttpRequest {
      method:  Method::Put,
      url:     upload_url,
      headers: vec![("Content-Type".to_owned(), "image/png".to_owned())],
      body:    Some(png),
   })
   .await
   .map_err(|e| format!("Ошибка загрузки PNG в Discord: {e:?}"))?;

   if !(200..300).contains(&put_resp.status) {
      return Err(format!("Upload PUT HTTP {}", put_resp.status));
   }

   // Step 3: Post the message referencing `uploaded_filename`.
   let msg_body = format!(
      "{{\"content\":\"\",\"attachments\":[{{\"id\":\"0\",\"filename\":\"{filename}\",\"uploaded_filename\":\"{}\"}}]}}",
      json_escape(&uploaded_filename)
   );
   let send_resp = discord_send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel_id}/messages"),
      body:   Some(msg_body),
   })
   .await
   .map_err(|e| format!("Ошибка отправки сообщения: {e:?}"))?;

   if !(200..300).contains(&send_resp.status) {
      return Err(format!("Discord messages HTTP {}", send_resp.status));
   }
   Ok(())
}

struct OwnSticker;

#[sunbird_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [http, discord_write, native],
   description: "1-click sticker button next to emoji: opens native Windows file picker, converts to 160x160 rounded sticker on transparent 320x160 PNG and uploads directly to Discord (no ImgBB, no API keys).",
   version: "0.3.1",
   author: "local",
)]
impl Plugin for OwnSticker {
   async fn init() -> Result<(), String> {
      let option = CommandOption {
         name:          "file".to_owned(),
         description:   "Выбери картинку с ПК (PNG/JPG/WebP/GIF)".to_owned(),
         kind:          OptionKind::Attachment,
         required:      true,
         choices:       Vec::new(),
         min_value:     None,
         max_value:     None,
         min_length:    None,
         max_length:    None,
         channel_types: Vec::new(),
         autocomplete:  false,
      };
      let cmd = declare_command(
         Hook::OwnSticker.into(),
         "ownsticker",
         "Отправить своё фото как компактный стикер (напрямую в Discord)",
         None,
         &CommandShape::Options(vec![option]),
      )
      .map_err(|e| format!("Не удалось зарегистрировать /ownsticker: {e:?}"))?;

      let (button, mounted) = match Node::create(
         Hook::ComposerButton.into(),
         &Component::Button(Button {
            label:    "Отправить фото как стикер".to_owned(),
            icon:     Some(Icon::Svg(STICKER_PLUS_SVG.to_owned())),
            style:    ButtonStyle::Icon,
            active:   false,
            disabled: false,
         }),
      ) {
         Ok(btn) => match mount("composer-actions", &btn) {
            Ok(m) => (Some(btn), Some(m)),
            Err(_) => (None, None),
         },
         Err(_) => (None, None),
      };

      HANDLES.with_borrow_mut(|h| {
         h._command = Some(cmd);
         h._button = button;
         h._mounted = mounted;
      });
      // Preload the native picker DLL once at startup so clicking the icon is instant.
      let _ = ensure_native().await;
      Ok(())
   }

   async fn ui_event(tag: Hook, event: Event, place: Place) {
      if !matches!(tag, Hook::ComposerButton) || !matches!(event, Event::Press) {
         return;
      }

      let Some(channel_id) = place.channel else {
         toast("Не удалось определить текущий канал");
         return;
      };

      let lib = match ensure_native().await {
         Ok(id) => id,
         Err(_) => {
            let _ = insert_composer("/ownsticker ");
            return;
         },
      };

      let bytes = match native::call(lib, "pick_file", &[]) {
         Ok(Some(data)) if !data.is_empty() => data,
         Ok(_) => return, // cancelled
         Err(err) => {
            toast(&format!("OwnSticker: {err}"));
            return;
         },
      };

      let options = Options::load();
      let radius = options.radius.clamp(0.0, 80.0) as f32;
      let canvas_width = options.canvas_width.round().clamp(160.0, 640.0) as u32;

      let png = match render_sticker_png(&bytes, radius, canvas_width, options.crop) {
         Ok(out) => out,
         Err(err) => {
            toast(&err);
            return;
         },
      };

      if let Err(err) = upload_and_send_discord(channel_id, png).await {
         toast(&err);
      }
   }

   async fn invoked(_tag: Hook, invocation: Invocation, place: Place) -> Outcome {
      let Some(channel_id) = place.channel else {
         return Outcome::Reply("Не удалось определить текущий канал.".to_owned());
      };

      let Some(file) = invocation.arguments.into_iter().find_map(|arg| match arg.value {
         OptionValue::Attachment(file) => Some(file),
         _ => None,
      }) else {
         return Outcome::Reply("Не удалось получить файл. Выбери картинку.".to_owned());
      };

      let options = Options::load();
      let radius = options.radius.clamp(0.0, 80.0) as f32;
      let canvas_width = options.canvas_width.round().clamp(160.0, 640.0) as u32;

      let png = match render_sticker_png(&file.bytes, radius, canvas_width, options.crop) {
         Ok(bytes) => bytes,
         Err(err) => return Outcome::Reply(err),
      };

      match upload_and_send_discord(channel_id, png).await {
         Ok(()) => Outcome::None,
         Err(err) => Outcome::Reply(err),
      }
   }
}
