# تكامل المتصفحات وإضافات التحميل (Browser Integration)

هذا المستند يشرح التكامل الجديد بين NOVA Video Downloader ومتصفحات Chrome وFirefox وBrave وEdge: كيف تلتقط الإضافة روابط التحميل وأزرار التحميل داخل الصفحات، وكيف تصل إلى محرك التحميل الموجود في التطبيق مع جلسة المتصفح، وكيف يُستأنف التحميل بعد إغلاق التطبيق أو فقد الطاقة.

## 1. المكوّنات

| المكوّن | المسار | الدور |
|---|---|---|
| إضافة المتصفح (مصدر واحد) | `browser-extension/shared/` | `background.js`، `content.js`، `popup.html`، `popup.js`، `icons/` |
| بيان Chromium (MV3) | `browser-extension/chromium/manifest.json` | يُستخدم لـ Chrome وBrave وEdge؛ معرّف الإضافة `bmbodmolnfbgdcpiflnccfladpfpefpj` (مشتق من `key`) |
| بيان Firefox (MV2) | `browser-extension/firefox/manifest.json` | معرّف الإضافة `nova-downloader@nova.app`، `strict_min_version: 115.0` |
| المضيف الأصلي (Native Messaging Host) | `crates/nova-native-host/` | برنامج Rust صغير يتحدث مع المتصفح عبر stdio وبصيغة الإطارات (4 بايت طول little-endian + JSON) |
| خدمة التكامل | `src-tauri/src/browser/mod.rs` | التجهيز التلقائي، الإصلاح، إعادة التثبيت، فحص الاتصال، التحديثات، فتح المجلدات/المتجر |
| كشف المتصفحات والإضافة | `src-tauri/src/browser/browsers.rs` | كشف تثبيت المتصفح وقراءة تفضيلات Chromium (`Secure Preferences`/`Preferences`) وFirefox (`extensions.json`) |
| مواد المكوّنات والتسجيل | `src-tauri/src/browser/components.rs` | نسخ ملفات الإضافة والمضيف، كتابة manifest الخاص بكل متصفح، تسجيل Registry عبر `advapi32` |
| الجسر المحلي | `src-tauri/src/browser/bridge.rs` | استماع على `127.0.0.1` بمنفذ تلقائي + توكن عشوائي لكل تشغيل + تحقق من الأصل |
| أوامر Tauri | `src-tauri/src/commands/browser.rs` | حالة المتصفحات، الإعداد/الإصلاح، فحص التحديثات، نافذة الالتقاط، فحص الرابط (probe) |
| نافذة الالتقاط (الواجهة) | `src/components/capture.ts` | نافذة تأكيد الالتقاط: الاسم، الحجم، النوع، الجلسة، العنوان، الرابط، مكان الحفظ، بدء/إلغاء/التحميل عبر المتصفح |
| بطاقات الإعدادات | `src/pages/settings.ts` + `src/components/browserIcons.ts` | قسم "تكامل المتصفحات وإضافات التحميل" بأربع بطاقات مستقلة |
| سكربتات التثبيت/الإصلاح/الإزالة | `scripts/install_browser_integration.ps1`، `repair_browser_integration.ps1`، `uninstall_browser_integration.ps1` | نفس عمل التطبيق لكن من سطر الأوامر (حقول ملفات + Registry) |

## 2. مسار الرسالة

1. **التقاط النقر** (`content.js`): يلتقط النقر على روابط التحميل المباشرة (حسب الامتداد أو خاصية `download` أو نص مثل "تحميل/Dowload") وعلى أزرار التحميل داخل الصفحات التي يمكن تحديد رابطها من `data-*` أو نموذج GET. يمنع الإجراء الافتراضي مؤقتاً ويسأل الخلفية.
2. **الخلفية** (`background.js`): تتصل بالمضيف الأصلي `nova_downloader` عبر `runtime.connectNative`، وتجمع ملفات تعريف الارتباط للرابط (`cookies.getAll`)، وترسل رسالة `capture`.
3. **المضيف الأصلي**: يتحقق من هوية المتصفح من وسائط التشغيل (أصل الإضافة أو معرّف Firefox أو مسار manifest)، يعيد بناء الرسالة بحقول معروفة فقط، ويقرأ `bridge.json` (من `host-config.json` أو `%APPDATA%\com.nova.videodownloader\browser\bridge.json`) ويرسلها إلى جسر التطبيق.
4. **الجسر**: يتحقق من التوكن (مقارنة ثابتة الزمن) ومن الأصل (`chrome-extension://bmbodm.../` أو `nova-downloader@nova.app`)، يسجل نبضة الاتصال، يرفع نافذة التطبيق ويُظهر نافذة الالتقاط (حدث `nova://browser-capture`).
5. **نافذة الالتقاط**: تفحص الرابط بطلب `GET` بمدى بايت واحد (`Range: bytes=0-0`) لجلب الحجم والنوع والاسم إن أمكن، ثم يختار المستخدم:
   - **بدء التحميل**: `browser_capture_decide("app")` ينشئ مهمة عبر `create_browser_download` التي تستخدم قاعدة البيانات و`DownloadManager` والمحرك الأصلي (`native` HTTP) مع حقن `Cookie` و`Referer` و`User-Agent` المحفوظة في جدول `download_auth` (Schema v2). المتصفح لا ينزّل نسخة ثانية.
   - **التحميل عبر المتصفح** أو **إلغاء**: يُرسل القرار إلى الإضافة (`browser` أو `cancel`)، وعند الإلغاء لا يُنزَّل شيء.
6. **الاحتياط**: إذا كان التطبيق مغلقاً أو تعذّر الاتصال أو رفض المحرك المهمة، تستلم الإضافة `browser` فيكمل المتصفح تحميله بشكل طبيعي. لا يُعطَّل أي تحميل عادي بسبب الإضافة.

### منع التكرار

- الروابط المعلّقة في نافذة الالتقاط تُسجَّل في الخلفية (`pendingUrls`) وأي `downloads.onCreated` لنفس الرابط يُلغى فوراً.
- بعد قرار `app` يُسجَّل الرابط في `acceptedUrls` لمدة 45 ثانية لإلغاء أي نسخة يبدأها المتصفح.
- التحميلات التي تبدأ عبر JavaScript (تُكتشف من `downloads.onCreated`): تُلغى نسخة المتصفح مؤقتاً وتُرسل للتطبيق، وإن لم يقبلها يُعاد تشغيلها عبر `downloads.download` مع استثناء من الالتقاط (`bypassUrls`) كي لا تدخل في حلقة.
- على مستوى التطبيق: `create_browser_download` يعيد استخدام أي مهمة نشطة بنفس الرابط (`find_active_by_download_url`) ويبلّغ الواجهة `duplicate: true`.

## 3. الأمان

- لا يُنفَّذ أي كود أو أمر قادم من الصفحات؛ الإضافة ترسل بيانات فقط، والمضيف الأصلي والتطبيق يعيدان بناء الحقول المعروفة ويتجاهلان أي حقول أخرى.
- الجسر يستمع على `127.0.0.1` فقط، ويتطلب توكن 64 حرفاً hex يُكتب ذرياً في `bridge.json` مع كل تشغيل (الملف محمي بصلاحيات مجلد المستخدم).
- التحقق من الأصل يقتصر على معرّفي الإضافة المضمّنين؛ المضيف الأصلي يرفض أي وسائط تشغيل لا تطابقها.
- لا تُكتب أي تشخيصات على `stdout` الخاص بالمضيف الأصلي (السجل في `browser/native-host.log` وعلى stdout رسائل البروتوكول فقط).
- الكوكيز تبقى في الخلفية (Rust) ولا تصل إلى واجهة نافذة الالتقاط؛ الواجهة تعرف فقط `hasSession`.
- ملفات تعريف الارتباط تُقتطع عند 16000 بايت، والرسائل الواردة عند 1MiB، والإطارات في الجسر عند 4MiB.
- لا تُشغَّل الملفات المنزَّلة تلقائياً، ولا تُستبدل أسماء الملفات الممرَّرة من الصفحة (`file_name` فقط وبلا محارف مسارات في الواجهة).
- HTTPS مطلوب من المحرك مع التحقق من الشهادات (rustls)؛ التطبيق لا يتجاوز DRM أو CAPTCHA.

## 4. التجهيز التلقائي والإصلاح

- **أول تشغيل / بعد تحديث التطبيق**: `BrowserService::new` يتحقق من ملف `browser/.initialized` (يحمل إصدار التطبيق) ومن سلامة المكوّنات المشتركة؛ إن لزم يشغّل إعداداً كاملاً للمتصفحات الأربعة ويخزّن تقريراً مستقلاً لكل متصفح في `browser/setup-report.json`.
- **مواد الإضافة**: تُنسخ من موارد التطبيق `browser-extension/{shared,chromium,firefox}` إلى `%APPDATA%\com.nova.videodownloader\browser\extensions\<browser>\` مع كتابة `browser-target.js` الذي يحمل هوية المتصفح.
- **المضيف الأصلي**: يُنسخ بجانب بصمة SHA-256 في اسمه `nova-native-host-<version>-<sha8>.exe` (كي لا يفشل التحديث على Windows عندما يكون ملف قيد التشغيل) مع `host-config.json` الذي يحمل مسار `bridge.json` والسجل.
- **التسجيل**:
  - Chrome: `HKCU\Software\Google\Chrome\NativeMessagingHosts\nova_downloader` → مسار `browser\manifests\nova_downloader.chrome.json` (قيمة افتراضية).
  - Brave: `HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\nova_downloader`.
  - Edge: `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\nova_downloader`.
  - Firefox: ملف `%APPDATA%\Mozilla\NativeMessagingHosts\nova_downloader.json` (`allowed_extensions: ["nova-downloader@nova.app"]`).
- **الفحص الموضعي** (`inspect_local`) يرصد أكواد المشكلات: `browser_not_installed`، `components_missing`، `components_outdated`، `extension_files_missing`، `registry_missing`، `registry_wrong_path`، `host_manifest_missing`، `host_manifest_wrong_path`، `host_manifest_wrong_extension_id`، `host_manifest_invalid`، `extension_not_installed`، `extension_disabled`، `extension_version_mismatch`، `connection_failed`، `bridge_unavailable`. كل كود يظهر كشريحة عربية في بطاقة المتصفح، و"إصلاح" يعيد فقط ما هو ناقص/خاطئ دون إعادة تثبيت التطبيق.
- **زر التثبيت في البطاقة**: إن كانت الإضافة منشورة في متجر (ملف `browser-extension/store.json` اختياري) يُفتح رابط المتجر؛ وإلا يُفتح مجلد الإضافة الجاهز في Explorer مع نسخ مساره وعرض الخطوات الكاملة المطابقة للمسارات الفعلية:
  - Chrome: `chrome://extensions` → وضع المطور → "Load unpacked" → اختيار مجلد الإضافة → فحص الاتصال.
  - Brave: `brave://extensions` بنفس الخطوات.
  - Edge: `edge://extensions` → وضع المطور → "Load unpacked".
  - Firefox: التوزيع الرسمي يتطلب إضافة موقّعة من Mozilla (ملف XPI موقّع)؛ التحميل المؤقت عبر `about:debugging` للاختبار فقط وليس حلاً نهائياً. ملف المضيف الأصلي الخاص به جاهز في `%APPDATA%\Mozilla\NativeMessagingHosts\nova_downloader.json`.

## 5. استئناف التحميل بعد إغلاق التطبيق أو فقد الطاقة

هذا الجزء مشترك بين كل التحميلات (المباشرة والملتقطة من المتصفح):

- **نقاط تفتيش ذرية** (`crates/nova-core/src/downloader/checkpoint.rs`): لكل مهمة ملف `resume/<job>.json` يُكتب عبر ملف مؤقت + `fsync` + إعادة تسمية، ويحتوي الرابط، المسار النهائي، الحجم الكلي، البايتات المنزَّلة، العدد الفعلي للاتصالات، الحالة، `ETag`، `Last-Modified`، ودعم Range. يُحدَّث أثناء التحميل (كل ثانية على الأكثر)، عند الإيقاف المؤقت/الإلغاء، وعند الإنهاء.
- **قفل الجلسة** (`session.lock`): عند بدء التشغيل يتحقق التطبيق من وجود القفل؛ غيابه يعني أن التطبيق أُغلق بشكل غير نظيف (انهيار/قطع طاقة). يُستدعى `restore_on_startup(unclean)` فيحوّل المهام غير المنتهية إلى "متوقف مؤقتاً" مع نسبة التقدم السابقة، وتظهر أزرار الاستئناف و"استئناف المعلّقة" (تُستأنف كل المهام المتوقفة دفعة واحدة في حدود التزامن).
- **الإغلاق النظيف**: `pause_all_for_shutdown` يوقف كل المهام النشطة ويكتب نقاط التفتيش ثم يضع القفل.
- **الاستئناف**: يعيد المحرك قراءة البايتات الموجودة فعلياً في الأجزاء ويطلب من الخادم المدى المتبقي (`Range`). قبل الدمج يتحقق من أن المورد لم يتغير (ETag / Last-Modified / الحجم / الرابط)؛ إن تغيّر يُرجع `NovaError::ResumeImpossible` برسالة واضحة **دون حذف الأجزاء القديمة أو دمج أجزاء غير متوافقة**، وزر "إعادة المحاولة" هو قرار المستخدم الصريح لمسح الأجزاء والبدء من جديد.
- **الكتابة الآمنة**: التجميع النهائي يتم في ملف مؤقت بجانب الهدف (`.nova-assembling`) مع `fsync` ثم إعادة تسمية ذرية؛ الملفات المكتملة لا تُحمَّل مجدداً عند إعادة التشغيل.
- **الشبكة**: إعادة محاولة تلقائية مع تراجع تدريجي عند انقطاع الاتصال، وفحص دعم الاستئناف من ترويسات الخادم قبل الاعتماد عليه.
- **المصادقة**: ترويسات `DownloadAuth` (كوكيز/Referer/User-Agent للمتصفح) تُحفظ في قاعدة البيانات وتُستخدم عند الاستئناف أيضاً، وتُنظَّف عند اكتمال المهمة.

## 6. البناء والتوزيع

- `.github/workflows/build-windows.yml` يبني الآن `cargo build --release -p nova-native-host` وينسخ `nova-native-host.exe` إلى `src-tauri/binaries/` قبل `npx tauri build --bundles nsis`، ويضمّن الموارد عبر `src-tauri/tauri.conf.json`:
  - `binaries/*` → `binaries/`
  - `browser-extension/shared` → `browser-extension/shared`
  - `browser-extension/chromium` → `browser-extension/chromium`
  - `browser-extension/firefox` → `browser-extension/firefox`
- `scripts/build_windows.ps1` يبني المضيف الأصلي أيضاً في الخطوة 5 من 6.
- خطوات البناء المحلي الكاملة في `BUILD_INSTALLER_AR.md` و`docs/BUILD_WINDOWS.md`.

## 7. الاختبارات

### 7.1 اختبارات آلية نُفِّذت فعلاً

| الاختبار | الأمر | النتيجة |
|---|---|---|
| محرك nova-core (وحدات + تكامل) | `cargo test -p nova-core` | 78 وحدة + 3 + 5 + 2 = 88 اختباراً ناجحاً |
| اختبار فقد الطاقة الحقيقي | `cargo test -p nova-core --test power_loss` | عملية تُقتل فجأة أثناء تنزيل 8MB ثم عملية جديدة تستأنف بـ Range دون البدء من الصفر؛ الملف النهائي مطابق بايتاً ببايت |
| المضيف الأصلي (وحدات) | `cargo test -p nova-native-host` | 8 اختبارات ناجحة |
| المضيف الأصلي (عملية حقيقية) | `cargo test -p nova-native-host --test host_process` | 4 اختبارات ناجحة (رفض أصل غير مصرح، ping عبر جسر وهمي مع التحقق من التوكن والأصل والإصدار، احتياط `browser` عند غياب التطبيق، رفض capture غير صالح، ونظافة stdout) |
| طبقة التطبيق | `cargo test -p nova-app --lib` | 12 اختباراً ناجحاً (الجسر، المتصفحات، المكوّنات، Registry، أسماء Content-Disposition) |
| واجهة TypeScript + Vite | `npm run build` | ناجح |
| فحص صياغة جافاسكربت الإضافة | `node --check` | `background.js`، `content.js`، `popup.js`، `make_icons.mjs` بلا أخطاء |
| تطابق مفاتيح الترجمة | سكربت فحص محلي | 300 مفتاحاً في كل من ar/en/fr؛ كل المفاتيح الحرفية المستخدمة في `src/` موجودة |
| **متصفحات حقيقية (Chrome/Brave/Edge) عبر `tests/browser-e2e/`** | `node tests/browser-e2e/run-browser.cjs ...` | **29/29 ناجحاً في كل متصفح** (Chrome 159.0.8154.113، Brave 159.0.8154.113، Edge 159.0.4402.55): تحميل الإضافة بالمعرّف `bmbodmolnfbgdcpiflnccfladpfpefpj`، ping حقيقي عبر Registry + manifest + `nova-native-host.exe` مع الأصل والتوكن وهوية المتصفح، التقاط PDF/ZIP/EXE/بدون امتداد/redirect/زر داخل الصفحة مع الكوكيز وReferer وUser-Agent، رابط محمي بجلسة، قرار `app` يمنع نسخة المتصفح، `browser` ينزّل عبر المتصفح، `cancel` لا ينزّل شيئاً، التقاط تحميل JavaScript عبر `downloads.onCreated`، منع التكرار، إغلاق التطبيق يكمل التحميل في المتصفح، وإعادة تشغيل التطبيق تعيد الاتصال |
| بناء المثبّت الرسمي (Windows MSVC) | GitHub Actions run 50450048948 (build-8) | نجح كاملاً وأنتج `NOVA.Video.Downloader_1.0.1_x64-setup.exe` (127,025,416 بايت) ونُشر في Release `build-8`؛ SHA-256 للملف المنزَّل يطابق `SHA256SUMS.txt`: `656DA8F6B4F5B21917FF3C32F712F06A2C5CC14C89C496FDA390AE81850FA1CB` |

> **ملاحظة صريحة عن اختبار المتصفحات:** نُفِّذ في متصفحات حقيقية (وضع headless بملف تعريف مؤقت معزول) مع تحميل الإضافة عبر أمر CDP ‏`Extensions.loadUnpacked` (لأن Chrome الرسمي الحديث يتجاهل `--load-extension`)، وباستخدام **جسر تطبيق محاكٍ** (`tests/browser-e2e/app-emulator.cjs`) يطبّق نفس بروتوكول `bridge.rs` بدلاً من تشغيل نافذة التطبيق الرسومية. لذلك لا يغطي هذا الاختبار: نافذة الالتقاط المرئية، ولا محرك التحميل الفعلي، ولا Firefox.

### 7.2 اختبارات لم تُنفَّذ بعد (تحتاج نافذة تطبيق مرئية / Firefox / جهازاً حقيقياً)

- Firefox غير مثبت في بيئة التطوير الحالية، فلم يُختبر تحميل إضافة MV2 ولا الـ XPI الموقّع ولا مضيفه الأصلي عملياً.
- تشغيل المثبّت `NOVA.Video.Downloader_1.0.1_x64-setup.exe` ونافذة الالتقاط **المرئية** مع المحرك الحقيقي (بدء التحميل، السرعة/التقدم/ETA الحقيقية، الاستئناف في التطبيق) — التطبيق الرسومي لم يُشغَّل في هذه الجلسة (البناء تم على GitHub Actions بـ MSVC؛ أداة GNU المحلية تفشل في ربط `nova_app_lib.dll`).
- صور/صوت/فيديو/ISO/ملف كبير/جلسة تسجيل دخول عبر المحرك الفعلي مع الكوكيز المحقونة (الالتقاط نفسه تحقق في المتصفحات الثلاثة، لكن تنزيل المحرك النهائي بهذه الترويسات لم يُنفَّذ تشغيلياً).
- قطع الشبكة وعودتها أثناء تحميل ملتقط، وإعادة تشغيل Windows أثناء تحميل (اختبار قتل العملية المفاجئ `power_loss` نُفِّذ على مستوى المحرك والاستئناف فقط).
- أزرار صفحة الإعدادات داخل الواجهة (تركيب/إصلاح/فحص اتصال/تحديث الإضافات) تُغطّى منطقياً باختبارات `nova-app --lib` واختبار السكربتات، لكن نقرها داخل النافذة المرئية لم يُنفَّذ.
- كل بند في `tests/manual_qa_checklist.md` قسم "تكامل المتصفحات وإضافات التحميل" يبقى غير محسوب ناجحاً حتى يُنفَّذ على جهاز Windows مع النافذة المرئية.

## 8. استكشاف الأخطاء

- سجل المضيف الأصلي: `%APPDATA%\com.nova.videodownloader\browser\native-host.log`.
- سجل التطبيق: `%APPDATA%\com.nova.videodownloader\logs\`.
- تقرير آخر إعداد/إصلاح: `%APPDATA%\com.nova.videodownloader\browser\setup-report.json`.
- نقط تفتيش الاستئناف: `%APPDATA%\com.nova.videodownloader\resume\`.
- التنظيف دون المساس بالبيانات: `scripts\uninstall_browser_integration.ps1` (و`-All` يحذف مجلد `browser` بالكامل فقط).
