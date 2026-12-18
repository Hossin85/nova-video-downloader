# بناء Windows خطوة بخطوة

هذا الدليل يفترض أنك لا تعرف البرمجة — انسخ الأوامر كما هي.

## الخطوة 0 — تجهيز المجلد

فك ضغط `NOVA_Video_Downloader_Full_Source.zip` في مجلد مثل `C:\dev\NOVA-Video-Downloader`
(يُفضَّل مسار قصير بدون مسافات أو حروف عربية).

افتح **موجه الأوامر (cmd)** في مجلد المشروع: من مستكشف الملفات اكتب في شريط العنوان `cmd` واضغط Enter.

## الخطوة 1 — فحص المتطلبات

```bat
powershell -ExecutionPolicy Bypass -File scripts\check_dependencies.ps1
```

سيطبع جدولاً بأيقونات:

- `[OK]` = موجود.
- `[MISS]` = ينقصك، وتحته سطر بأمر التثبيت المقترح.

## الخطوة 2 — تثبيت ما ينقص (إن وجد)

الأوامر القياسية لجهاز نظيف:

```bat
:: 1) Rust + MSVC
winget install Rustlang.Rustup
rustup default stable-msvc
winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

:: 2) Node.js
winget install OpenJS.NodeJS.LTS
```

ثم **أغلق نافذة الأوامر وافتحها من جديد** (حتى يتحدث PATH)، وأعد الخطوة 1 حتى تظهر رسالة:

```
RESULT: all required build components are present.
```

ملاحظات:
- عبئة *Desktop development with C++* إلزامية لأنها توفر `link.exe` الذي يربط ملف EXE.
- WebView2 **لا تحتاج تثبيته يدوياً**؛ المثبت النهائي يتكفل بذلك. إن ظهر تحذير في الفحص فتجاهله للبناء.

## الخطوة 3 — البناء بنقرة واحدة

```bat
BUILD_WINDOWS.bat
```

ماذا يفعل بالترتيب؟
1. يفحص المتطلبات (يوقف مع رسالة واضحة عند نقص مكوّن).
2. ينزّل المحركات إلى `src-tauri\binaries\` مع تحقق SHA-256 لـ yt-dlp.
3. ينفّذ `npm install`.
4. يبني الواجهة (`tsc` + `vite`).
5. يبني البرنامج (`npx tauri build --bundles nsis`) — أول مرة 5–20 دقيقة.
6. يطبع في النهاية مسار EXE ومسار المثبت بالأخضر.

أي فشل يطبع رسالة `BUILD FAILED: …` وتحتها حلول شائعة (أو حلّها القسم 13 من README).

## الخطوة 4 — مخرجات البناء

| المخرج | المسار |
|---|---|
| البرنامج | `target\release\nova-app.exe` |
| المثبت | `target\release\bundle\nsis\NOVA Video Downloader_1.0.1_x64-setup.exe` |

جرّب EXE مباشرة (double-click) — إن ظهرت الشاشة بيضاء فهذا WebView2 مفقود (عادة لا يحدث على Windows 11).

## الخطوة 5 — حزمة التوزيع (مثبت + Portable)

```bat
powershell -ExecutionPolicy Bypass -File scripts\package_release.ps1
```

ينتج مجلد `Release\`:
- `NOVA-Video-Downloader-Setup-1.0.1.exe` — المثبت (لغة التثبيت تُختار تلقائياً من لغة الويندوز، ويدعم العربية).
- `NOVA-Video-Downloader-1.0.1-Portable.zip` — نسخة محمولة (EXE + المحركات + README-PORTABLE.txt).

## بناء بدون إنترنت

إن كان الجهاز بلا إنترنت بعد أول بناء ناجح:

```bat
powershell -ExecutionPolicy Bypass -File scripts\build_windows.ps1 -SkipEngines
```

(الحِزم وnode_modules مخزّنة محلياً من البناء الأول؛ فقط المحركات جديدة عند التحديث.)

## بناء للتجربة السريعة

```bat
powershell -ExecutionPolicy Bypass -File scripts\build_windows.ps1 -Dev
```

ينفّذ فحص ترجمة سريع (`--no-bundle`) بدل بناء EXE كامل — مفيد بعد تعديل كود Rust.

## إعادة توليد الأيقونات (بعد تغيير الشعار)

ضع الصورة الجديدة بدل الملف المذكور ثم:

```bat
python scripts\make_icons.py
```

(يحتاج Python مع حزمة Pillow: `pip install pillow`)
