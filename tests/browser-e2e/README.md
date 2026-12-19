# اختبار E2E حقيقي للمتصفحات (بدون نافذة التطبيق)

هذه الأدوات تختبر مسار تكامل المتصفح كاملاً داخل متصفح حقيقي (Chrome / Brave / Edge):
الإضافة المحمّلة من المجلد المُجهَّز → `content.js` → `background.js` → **المضيف الأصلي الحقيقي** `nova-native-host` عبر تسجيل Registry وmanifest الحقيقيين → جسر التطبيق المحلي (`bridge.json` بتوكن).

بدل تشغيل واجهة التطبيق، يشغّل `app-emulator.cjs` جسراً محلياً يطبّق نفس بروتوكول `src-tauri/src/browser/bridge.rs` (`ping → pong`، `capture → capture-result`). لذلك **لا يغطي** هذا الاختبار نافذة الالتقاط المرئية ولا محرك التحميل نفسه ولا Firefox (غير مثبت في بيئة التطوير)؛ هذه تغطيها الاختبارات الآلية في `crates/` و`docs/BROWSER_INTEGRATION.md`.

## المتطلبات
- Node.js 22+ (يستخدم `WebSocket` المدمج).
- `nova-native-host.exe` مبني بـ `cargo build --release -p nova-native-host`.
- متصفح Chromium حديث يدعم أمر CDP ‏`Extensions.loadUnpacked` مع `--enable-unsafe-extension-debugging` (Chrome 159 / Brave 159 / Edge 159 في الاختبار المنفَّذ). Chrome الرسمي الحديث يتجاهل `--load-extension` لذلك يُستخدم أمر CDP.

## الخطوات
```powershell
# 1) خادم اختبار محلي: صفحة بروابط PDF/ZIP/EXE/صورة/صوت/فيديو/ISO/بدون امتداد/redirect/زر داخلي/جلسة تتطلب كوكي
node tests\browser-e2e\server.cjs

# 2) تجهيز الإضافة والمضيف الأصلي في مجلد بيانات مؤقت (يكتب مفاتيح HKCU لـ nova_downloader فقط)
$data = "$env:TEMP\nova-e2e-data"
powershell -ExecutionPolicy Bypass -File scripts\install_browser_integration.ps1 `
  -DataDir $data -HostExe target\release\nova-native-host.exe

# 3) متصفح تلو الآخر (كل تشغيل يستخدم ملف تعريف مؤقتاً معزولاً)
node tests\browser-e2e\run-browser.cjs chrome "C:\Program Files\Google\Chrome\Application\chrome.exe" "$data\browser" 9333
node tests\browser-e2e\run-browser.cjs brave  "C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe" "$data\browser" 9334
node tests\browser-e2e\run-browser.cjs edge   "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" "$data\browser" 9335

# 4) تنظيف التسجيل والملفات المؤقتة (لا يمس إعدادات التطبيق أو قاعدة البيانات)
powershell -ExecutionPolicy Bypass -File scripts\uninstall_browser_integration.ps1 -DataDir $data -All
Remove-Item -Recurse -Force $data
```

تُكتب نتائج كل متصفح في `%TEMP%\nova-e2e-results-<label>.json`.

## ما يفحصه السكربت (29 فحصاً لكل متصفح)
- تحميل الإضافة والحصول على المعرّف `bmbodmolnfbgdcpiflnccfladpfpefpj`.
- `ping` حقيقي عبر Native Messaging مع تحقق الأصل والتوكن وهوية المتصفح `chrome/brave/edge` والإصدار.
- التقاط روابط PDF/ZIP/EXE (مع `download`)/بدون امتداد/redirect/زر داخل الصفحة، وتحقق من تمرير الكوكيز و`Referer` و`User-Agent`.
- رابط محمي بكوكي جلسة (`sid=ok`): التُقط مع الكوكي.
- قرار التطبيق `app`: لا تُنزَّل نسخة في المتصفح.
- قرار `browser`: يعمل الاحتياط وينزّل المتصفح الملف.
- قرار `cancel`: لا يُنزَّل شيء.
- تحميل يبدأ من JavaScript (بدون نقر رابط) عبر `downloads.onCreated`: يُلتقط ويُلغى نسخة المتصفح.
- منع التكرار: تحميل لاحق لنفس الرابط المقبول يُلغى بلا التقاط ثانٍ.
- إغلاق التطبيق (اختفاء الجسر): التحميل بالنقر وبـ JavaScript يكمل في المتصفح بشكل طبيعي.
- إعادة تشغيل التطبيق والمتصفح ما زال مفتوحاً: النقرة التالية تعيد الاتصال وتُلتقط.
