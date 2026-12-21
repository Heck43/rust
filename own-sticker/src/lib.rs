use std::{
   cell::RefCell,
   io::Cursor,
};

use exports::sunbird::plugin::ui_handler::Event;
use image::{
   ImageFormat,
   Rgba,
   RgbaImage,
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
      Mounted,
      Node,
      Component,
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
      key = "imgbbKey",
      title = "ImgBB API key",
      description = "Free API key from https://api.imgbb.com/",
      default = "",
      secret
   )]
   imgbb_key:    String,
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
      image::imageops::resize(&cropped, STICKER_SIZE, STICKER_SIZE, FilterType::Lanczos3)
   } else {
      let scale = (STICKER_SIZE as f32 / src_w as f32).min(STICKER_SIZE as f32 / src_h as f32);
      let draw_w = ((src_w as f32 * scale).round() as u32).max(1);
      let draw_h = ((src_h as f32 * scale).round() as u32).max(1);
      image::imageops::resize(&rgba, draw_w, draw_h, FilterType::Lanczos3)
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

   let mut out = Vec::new();
   canvas
      .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
      .map_err(|e| format!("Ошибка кодирования PNG: {e}"))?;
   Ok(out)
}

fn build_multipart(api_key: &str, png: &[u8]) -> (String, Vec<u8>) {
   let boundary = "----OwnStickerWasmBoundary7e3a91c2";
   let mut body = Vec::with_capacity(png.len() + 512);

   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"key\"\r\n\r\n{api_key}\r\n"
      )
      .as_bytes(),
   );
   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nsticker\r\n"
      )
      .as_bytes(),
   );
   body.extend_from_slice(
      format!(
         "--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"sticker.png\"\r\nContent-Type: image/png\r\n\r\n"
      )
      .as_bytes(),
   );
   body.extend_from_slice(png);
   body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

   (format!("multipart/form-data; boundary={boundary}"), body)
}

async fn upload_to_imgbb(api_key: &str, png: &[u8]) -> Result<String, String> {
   let (content_type, body) = build_multipart(api_key, png);
   let req = HttpRequest {
      method:  Method::Post,
      url:     "https://api.imgbb.com/1/upload".to_owned(),
      headers: vec![("Content-Type".to_owned(), content_type)],
      body:    Some(body),
   };
   let resp = fetch(req).await.map_err(|e| format!("Ошибка сети: {e:?}"))?;
   let text = String::from_utf8_lossy(&resp.body);
   let parsed = JsonValue::parse(&text)
      .ok_or_else(|| format!("Некорректный ответ ImgBB (HTTP {})", resp.status))?;

   if !(200..300).contains(&resp.status) {
      let msg = parsed
         .get("error")
         .and_then(|e| e.get("message").or(Some(e)))
         .and_then(|m| m.text())
         .unwrap_or_else(|| format!("HTTP {}", resp.status));
      return Err(format!("Ошибка ImgBB: {msg}"));
   }

   let url = parsed
      .get("data")
      .and_then(|d| d.get("url"))
      .and_then(|u| u.text())
      .unwrap_or_default();
   if !url.starts_with("https://") {
      return Err("ImgBB не вернул ссылку на картинку.".to_owned());
   }
   Ok(url)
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

#[derive(sunbird_sdk::ToJson)]
struct MessageBody {
   content: String,
}

async fn send_url_to_channel(channel_id: u64, url: &str) -> Result<(), String> {
   let body = sunbird_sdk::to_json(&MessageBody {
      content: url.to_owned(),
   });
   let resp = discord_send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel_id}/messages"),
      body:   Some(body),
   })
   .await
   .map_err(|e| format!("Ошибка отправки: {e:?}"))?;
   if !(200..300).contains(&resp.status) {
      return Err(format!("Discord HTTP {}", resp.status));
   }
   Ok(())
}

struct OwnSticker;

#[sunbird_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [http, discord_write, native],
   description: "1-click sticker button next to emoji: opens native Windows file picker, converts to 160x160 rounded sticker on transparent 320x160 PNG, uploads to ImgBB and sends directly into chat.",
   version: "0.2.0",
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
         "Отправить своё фото как компактный стикер (WASM)",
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
      Ok(())
   }

   async fn ui_event(tag: Hook, event: Event, place: Place) {
      if !matches!(tag, Hook::ComposerButton) || !matches!(event, Event::Press) {
         return;
      }

      let options = Options::load();
      let api_key = options.imgbb_key.trim().to_owned();
      if api_key.is_empty() {
         toast("Укажи ImgBB API key в Настройки → Sunbird → OwnSticker");
         return;
      }
      let Some(channel_id) = place.channel else {
         toast("Не удалось определить текущий канал");
         return;
      };

      // Try native 1-click Windows file picker (no /ownsticker, no Enter).
      let lib = match ensure_native().await {
         Ok(id) => id,
         Err(_) => {
            // Fallback to inserting /ownsticker if native grant wasn't accepted yet.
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

      let radius = options.radius.clamp(0.0, 80.0) as f32;
      let canvas_width = options.canvas_width.round().clamp(160.0, 640.0) as u32;

      let png = match render_sticker_png(&bytes, radius, canvas_width, options.crop) {
         Ok(out) => out,
         Err(err) => {
            toast(&err);
            return;
         },
      };

      match upload_to_imgbb(&api_key, &png).await {
         Ok(url) => {
            if let Err(err) = send_url_to_channel(channel_id, &url).await {
               toast(&err);
            }
         },
         Err(err) => toast(&err),
      }
   }

   async fn invoked(_tag: Hook, invocation: Invocation, _place: Place) -> Outcome {
      let options = Options::load();
      let api_key = options.imgbb_key.trim().to_owned();
      if api_key.is_empty() {
         return Outcome::Reply(
            "Укажи ImgBB API key в Настройки → Sunbird → OwnSticker.".to_owned(),
         );
      }

      let Some(file) = invocation.arguments.into_iter().find_map(|arg| match arg.value {
         OptionValue::Attachment(file) => Some(file),
         _ => None,
      }) else {
         return Outcome::Reply("Не удалось получить файл. Выбери картинку.".to_owned());
      };

      let radius = options.radius.clamp(0.0, 80.0) as f32;
      let canvas_width = options.canvas_width.round().clamp(160.0, 640.0) as u32;

      let png = match render_sticker_png(&file.bytes, radius, canvas_width, options.crop) {
         Ok(bytes) => bytes,
         Err(err) => return Outcome::Reply(err),
      };

      match upload_to_imgbb(&api_key, &png).await {
         Ok(url) => Outcome::Send(url),
         Err(err) => Outcome::Reply(err),
      }
   }
}
