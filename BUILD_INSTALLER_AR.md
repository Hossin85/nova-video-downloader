# تحويل NOVA Video Downloader إلى مثبّت Windows (Setup.exe)

المشروع مبني بـ **Tauri 2 (Rust + TypeScript)** ويُنتج مثبّت **NSIS** احترافياً: تثبيت للمستخدم الحالي دون صلاحيات مسؤول، واجهة عربية/إنجليزية/فرنسية، اختصار سطح المكتب وقائمة ابدأ، مُزيل تثبيت، وتنزيل WebView2 تلقائياً عند غيابه. محركا yt-dlp وFFmpeg يُدمجان داخل المثبّت.

> ملاحظة: لا يمكن بناء مثبّت Windows إلا على Windows (أو على خادم Windows في GitHub). الحزمة جاهزة لذلك بالكامل.

## الطريقة 1 — على جهازك (نقرتان)
1. ثبّت مرة واحدة (PowerShell كمسؤول):
   ```
   winget install Rustlang.Rustup
   winget install OpenJS.NodeJS.LTS
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   rustup default stable-msvc
   ```
   ثم أعد تشغيل الجهاز.
2. فك ضغط المجلد في مسار قصير بلا مسافات، مثل `C:\NOVA`.
3. انقر مرتين على **`BUILD_WINDOWS.bat`** (أول بناء 10–20 دقيقة).
4. المثبّت في: `target\release\bundle\nsis\NOVA Video Downloader_1.1.0_x64-setup.exe`
   وسيُفتح المجلد تلقائياً ويُطبع SHA-256.
5. (اختياري) شغّل `scripts\package_release.ps1` لتجميع مجلد `Release\` فيه المثبّت + نسخة محمولة + `SHA256SUMS.txt`.

## الطريقة 2 — بدون تثبيت أي شيء (GitHub Actions)
1. أنشئ مستودعاً **خاصاً** وارفع محتوى المجلد (ملف `.gitignore` جاهز).
2. Actions ← **Build Windows Installer** ← Run workflow. بعد دقائق نزّل الملف من Artifacts.
3. للنشر: أنشئ وسم `v1.1.0` وسيُرفق المثبّت بصفحة Release تلقائياً.

## ما الذي تم إصلاحه في هذه النسخة
- مسار المخرجات: المشروع Cargo workspace لذا المجلد هو `target\release` وليس `src-tauri\target\release`؛ كانت السكربتات تبلّغ بعدم وجود مثبّت.
- أخطاء PowerShell 5.1: كان تحويل stderr الخاص بـ cargo إلى خطأ قاتل يوقف البناء مبكراً.
- فحص MSVC لم يكن يعمل إلا إذا كان Rust غير مثبّت؛ أصبح دائماً، مع التأكد أن Rust يستهدف msvc.
- رقم النسخة في الحزمة المحمولة يُقرأ من `tauri.conf.json` بدل 1.0.0 الثابت، مع ملف `SHA256SUMS.txt`.
- بيانات المثبّت: الناشر، حقوق النشر، صفحة الترخيص، ضغط LZMA.
- `.gitignore` يستثني `/target/`؛ والـ workflow يرفع المثبّت إلى Release عند الوسوم.

## توقيع المثبّت (يُنصح به قبل التوزيع)
المثبّت غير الموقّع يظهر في SmartScreen ويُصنَّف أحياناً خطأً من مضادات الفيروسات (مثل Kaspersky). الحلول:
1. توقيعه بشهادة Code Signing (OV/EV)، ثم أضف في `tauri.conf.json` تحت `bundle.windows` الحقل `certificateThumbprint` مع `digestAlgorithm: "sha256"` و`timestampUrl`.
2. إرسال الملف كـ False Positive عبر opentip.kaspersky.com.
3. بناؤه من المصدر على جهازك بدل ملف من مصدر مجهول.

## استكشاف الأخطاء
| الرسالة | الحل |
|---|---|
| `link.exe not found` | ثبّت حمل VCTools أعلاه |
| `unknown target` / linker | `rustup default stable-msvc` |
| فشل تنزيل المحركات | تأكد من الاتصال بـ github.com ثم أعد التشغيل (الموجود يُتخطى) |
| بناء فاشل بعد تعديل | احذف `target` و`node_modules` وأعد المحاولة |
