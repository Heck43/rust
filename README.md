# OwnSticker (Rust / WASM для Sunbird)

Один файл `own-sticker.wasm` — **без Python, `.bat`, `.vbs`, `localhost` и автозапуска**.
Прямо внутри Discord Phoenix:
- принимает любое фото через `/ownsticker` (PNG / JPG / WebP / GIF),
- сжимает его в **`160×160` со скруглением** на **прозрачном холсте `320×160 px`**,
- заливает напрямую на ImgBB (raw `multipart/form-data`),
- отправляет ссылку в чат через `Outcome::Send`.

## Как собрать (GitHub Actions, без установки Rust на ПК)
1. Создай новый репозиторий на GitHub (можно приватный).
2. Залей туда все файлы из этой папки (включая `.github/workflows/build.yml`).
3. Открой вкладку **Actions** → дождись завершения **Build OwnSticker WASM**.
4. Скачай артефакт **`own-sticker-wasm`** → внутри будет готовый `own-sticker.wasm`.

## Как установить в Sunbird
1. **Discord Phoenix → Настройки → Sunbird → Plugins → Install from file** → выбери `own-sticker.wasm`.
2. В настройках плагина вставь бесплатный ключ в **ImgBB API key** (https://api.imgbb.com/).
3. В любом чате используй **`/ownsticker`**.
