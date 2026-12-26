# خطة إضافة خدمة DocFetcher (البحث داخل الملفات + دعم DWG) إلى RustyFiles

> **تعليمات لأي Agent يكمل العمل:**
> 1. اقرأ هذا الملف بالكامل قبل البدء، وتابع من أول خطوة غير مكتملة (`- [ ]`).
> 2. بعد إتمام كل خطوة، حدّث مربع الاختيار إلى `- [x]` فوراً.
> 3. **قاعدة العزل (Upstream-Safe):** هذا المستودع فورك (`sn-features`) من `gelenmedya/rustyfiles`. يجب أن يبقى 99% من الكود في ملفات مستقلة (`crates/rf-docfetcher/` و `crates/rf-app/src/services/docfetcher_*.rs`) مع أقل تعديل ممكن على ملفات الأبستريم، وتوثيق كل hook في `FORK.md`.
> 4. لا تعدّل على فرع `main` أبداً؛ العمل فقط على `sn-features`.

---

## نظرة عامة على البنية

- **الـ Crate المستقل:** `crates/rf-docfetcher/`
  - محرك الفهرسة والبحث: `tantivy`
  - محللات الصيغ (Parsers): النصوص العادية، PDF، Office الحديث (`docx`, `xlsx`)، HTML، وملفات **DWG** (عبر `dwg2dxf` / `ODAFileConverter` كخيار أساسي + ماسح نصوص ثنائي مدمج كبديل فوري).
- **خدمة التطبيق (GPUI):** `crates/rf-app/src/services/`
  - `docfetcher_runtime.rs`: إدارة الفهارس، الفهرسة في الخلفية (threads)، والبحث.
  - `docfetcher_page.rs`: واجهة المستخدم في GPUI (شريط البحث، اختيار المجلدات، فلاتر الصيغ، جدول النتائج، معاينة النص، وفتح الملف/المجلد في RustyFiles).
- **نقاط الربط (Minimal Hooks):**
  - `Cargo.toml` (إضافة `crates/rf-docfetcher` للـ workspace و `rf-app`).
  - `crates/rf-app/src/services/mod.rs` و `view.rs`.
  - `crates/rf-app/src/workspace.rs` (داخل بلوك `SN-BEGIN services` / `SN-END services` فقط).
  - `crates/rf-app/locales/ar.json` (نصوص عربية فقط).
  - `FORK.md` (توثيق الإضافة).

---

## المرحلة 0: التحضير وفحص المستودع
- [x] التحقق من الفرع الحالي (`git branch` يجب أن يكون `sn-features`) وحالة المستودع (`git status`).
- [x] التأكد من نجاح البناء الحالي قبل أي تعديل: `cargo check -p rf-app`.
- [x] مراجعة `crates/rf-app/src/services/mod.rs` و `view.rs` و `workspace.rs` لفهم نمط تسجيل الخدمات الحالية (مثل `sync` أو `azkar`).

---

## المرحلة 1: إنشاء الـ Crate المستقل (`crates/rf-docfetcher`)
- [x] إنشاء مجلد `crates/rf-docfetcher` مع `Cargo.toml` (الاعتماديات: `tantivy`, `walkdir`, `anyhow`, `serde`, `toml`, ومكتبات تحليل المستندات مثل `pdf-extract`, `calamine`, `quick-xml`, `zip`).
- [x] إضافة `"crates/rf-docfetcher"` إلى `[workspace.members]` في `Cargo.toml` الجذري.
- [x] إنشاء `src/lib.rs` وتحديد الواجهة العامة (`DocFetcherEngine`, `IndexConfig`, `SearchResult` مع `match_location` و `match_snippet`, `FileKind`).
- [x] إنشاء `src/parsers/mod.rs` وتنفيذ محلل النصوص العادية (`txt`, `md`, `json`, `xml`, `csv`, `log`, `dxf`).
- [x] إنشاء `src/parsers/dwg.rs`:
  - [x] دعم التحويل عبر أداة خارجية (`dwg2dxf` / `ODAFileConverter`) لاستخراج `TEXT` / `MTEXT` / `ATTRIB` من DXF.
  - [x] دعم الماسح الثنائي المدمج (Fallback) لاستخراج النصوص المقروءة مباشرة عند عدم توفر أداة خارجية.
- [x] إنشاء `src/parsers/pdf.rs` لاستخراج النصوص من ملفات `.pdf`.
- [x] إنشاء `src/parsers/office.rs` لاستخراج النصوص من `.docx` و `.xlsx` (و `.odt` / `.ods` إن أمكن).
- [x] إنشاء `src/indexer.rs` لإدارة فهرس `tantivy` (تخزين الفهرس في `%APPDATA%\rustyfiles\docfetcher_index\`)، مع ضبط **Unicode Tokenizer** لدعم النصوص العربية والمختلطة، وفهرسة **جميع الملفات** (الاسم، المسار، الحجم، النوع، وتاريخ التعديل) ليبقى البحث سريعاً جداً حتى في "الجهاز كامل"، مع فهرسة المحتوى النصي الكامل للصيغ المدعومة، ودعم الفهرسة التزايدية (تخطي الملفات غير المعدّلة حسب `modified_time` و `size`).
- [x] كتابة اختبارات وحدة (`cargo test -p rf-docfetcher`) تغطي الفهرسة والبحث لملفات نصية وDWG.

---

## المرحلة 2: طبقة التشغيل في الخلفية (`docfetcher_runtime.rs`)
- [x] إنشاء `crates/rf-app/src/services/docfetcher_runtime.rs`.
- [x] حفظ واسترجاع إعدادات الخدمة في `%APPDATA%\rustyfiles\docfetcher.toml` (المجلدات المفهرسة، مسار أداة التحويل الاختيارية `dwg2dxf` / `ODAFileConverter` لدعم النصوص العربية والـ Blocks في DWG بدقة 100%، الصيغ المفعّلة).
- [x] تنفيذ حالة عامة آمنة (`Mutex`) تتيح:
  - [x] بدء الفهرسة في Thread منفصل بالخلفية مع تتبع التقدم (`indexed_count`, `total_files`, `is_indexing`, `last_error`).
  - [x] تنفيذ البحث وإرجاع النتائج مع المقتطفات (Snippets) ومسار الملف ونوعه.
- [x] التأكد من عدم استخدام `unwrap()` في مسارات الملفات حتى لا يتعطل التطبيق بسبب ملف تالف.

---

## المرحلة 3: واجهة المستخدم في GPUI (`docfetcher_page.rs`)
- [x] إنشاء `crates/rf-app/src/services/docfetcher_page.rs`.
- [x] **الشريط العلوي (Single-line Top Bar):** سطر واحد يضم:
  - [x] حقل البحث الفوري.
  - [x] محدد المسار عبر زر **"تحديد مسار (Select Path)"** (نافذة اختيار مجلد) أو **"الجهاز كامل (Entire PC)"** (بدون كتابة يدوية).
  - [x] فلاتر التخصيص: نوع الملف (`الكل`, `DWG`, `PDF`, `Office`, `نصوص`) + فلتر الحجم (مثل: الكل، صغير، متوسط، كبير، أو نطاق حجم).
  - [x] زر "تحديث الفهرس" ومؤشر حالة/تقدم الفهرسة.
- [x] **الكارد الرئيسي (Full-height Results Card):** يأخذ كامل المساحة المتبقية أسفل الشريط العلوي، بتصميم مطابق لـ RustyFiles / Windows File Explorer:
  - [x] جدول بأعمدة قابلة للترتيب عند النقر على رأس العمود (الاسم، المسار، الحجم، النوع، تاريخ التعديل، **مكان التطابق `Match Location`** مثل: صفحة رقم / سطر / ورقة، ومقتطف النص المطابق `Match Snippet`).
  - [x] دعم النقر المزدوج لفتح الملف مباشرة، أو فتح مسار الملف في **تبويب جديد (New Tab)** داخل RustyFiles.
  - [x] قائمة كليك يمين (Context Menu) تدعم جميع عمليات الملفات المسموحة في RustyFiles: **فتح، فتح المسار في تبويب جديد، نسخ (Copy)، قص (Cut)، لصق (Paste)، حفظ/تصدير، مشاركة (Share)، حذف (Delete)، إعادة تسمية**.
- [x] تسجيل `docfetcher_runtime` و `docfetcher_page` في `crates/rf-app/src/services/mod.rs` و `crates/rf-app/src/services/view.rs`.

---

## المرحلة 4: الربط بالسايدبار والترجمة والتوثيق (Minimal Hooks)
- [x] إضافة `rf-docfetcher = { path = "../rf-docfetcher" }` في `crates/rf-app/Cargo.toml`.
- [x] إضافة صف `sb-docfetcher` في `crates/rf-app/src/workspace.rs` **حصرياً** داخل بلوك `SN-BEGIN services` / `SN-END services` ليرتبط بـ `Location::Service("docfetcher")`.
- [x] إضافة النصوص العربية الخاصة بالخدمة في `crates/rf-app/locales/ar.json`.
- [x] تحديث `FORK.md` بتوثيق الـ Crate الجديد ونقاط الربط المضافة.

---

## المرحلة 5: التحقق والاختبار النهائي
- [x] تشغيل `cargo check -p rf-app` والتأكد من عدم وجود أخطاء.
- [x] تشغيل `cargo test -p rf-docfetcher` و `cargo test -p rf-app --lib services::`.
- [ ] تشغيل `cargo clippy --all-targets -- -D warnings` وحل أي تحذيرات.
- [ ] بناء نسخة Release (`cargo build --release -p rf-app`) واختبارها عملياً على مجلد يحتوي على ملفات `.dwg` و `.pdf` و `.docx`.
- [x] **(ما بعد MVP)** إضافة مراقبة الملفات التلقائية عبر `notify` لتحديث الفهرس تلقائياً عند إضافة أو تعديل أي ملف في المجلدات المفهرسة.
- [ ] عمل Commit نظيف على فرع `sn-features`.

---

## المرحلة 6: ميزات ما بعد MVP (مطابقة DocFetcher الأصلي)
- [x] **دعم الأرشيف والصيغ الإضافية:**
  - [x] البحث داخل الملفات المضغوطة (`.zip`, `.rar`, `.7z`, `.tar`).
  - [x] دعم صيغ Office القديمة (`.doc`, `.ppt`) و `.rtf` و `.epub` و `.chm` و `.pst`.
- [x] **لوحة المعاينة (Preview Pane):** عرض نص الملف الكامل مع تظليل الكلمات المطابقة وأزرار التنقل بين التطابقات.
- [x] **مراقبة المجلدات التلقائية (`notify`):** تحديث الفهرس تلقائياً في الخلفية عند تعديل أو إضافة أي ملف.
- [x] **استثناءات Regex واختصار لوحة المفاتيح العام (Global Hotkey):** استثناء أنماط ملفات محددة من الواجهة وفتح البحث باختصار عام.

---

## المرحلة 7: إصلاح نقاط الضعف وتقوية المحرك والواجهة
- [x] **تحسين محرك البحث (`rf-docfetcher`):**
  - [x] تنفيذ الفهرسة التزايدية الفعلية (حذف النسخ القديمة وتخطي الملفات غير المعدّلة حسب `modified_time` و `size` لمنع التكرار).
  - [x] دعم البحث الجزئي (`WildcardQuery` / `N-gram`) للعثور على أجزاء الكلمات.
  - [x] إضافة تطبيع اللغة العربية (توحيد الهمزات `أ/إ/آ`، `ه/ة`، وإزالة التشكيل) قبل الفهرسة والبحث.
  - [x] استخراج رقم الصفحة الحقيقي في PDF لعرضه في `Match Location`.
  - [x] تحسين قراءة النصوص العربية / UTF-16LE في DWG.
- [ ] **تحسين واجهة المستخدم (`docfetcher_page.rs`):**
  - [x] استبدال حقل البحث البسيط بحقل نصي كامل يدعم اللصق (`Ctrl+V`)، التحديد، والمؤشر.
  - [x] ربط زر "تحديد مسار (Select Path)" بنافذة اختيار مجلد حقيقية (`rf-dialog`).
  - [x] بناء قائمة كليك يمين حقيقية (Context Menu) لعمليات: فتح في تبويب جديد داخل RustyFiles، نسخ، قص، لصق، مشاركة، حذف.
  - [x] إضافة شريط تقدم حي وزر إلغاء الفهرسة (Cancel).
  - [x] ربط جميع النصوص في `docfetcher_page.rs` بدالة الترجمة `t!(...)` لتظهر بالعربية.

---

## المرحلة 8: تحسين الأداء والسرعة (Performance & Optimization)
- [x] **إبقاء `Index` و `IndexReader` مفتوحين في الذاكرة:** عدم إعادة فتح الفهرس من القرص في كل عملية بحث (يجعل زمن البحث < 5ms).
- [x] **تأخير البحث أثناء الكتابة (Debounce ~150ms) + بحث في الخلفية:** تشغيل `search()` في Thread منفصل حتى لا تتجمد واجهة GPUI أثناء الكتابة السريعة.
- [x] **الفهرسة المتوازية (`rayon`):** استخراج النصوص من ملفات PDF/Office/DWG بالتوازي على جميع أنوية المعالج مع رفع ذاكرة `IndexWriter` (128MB+).
- [x] **تقليل حجم الفهرس:** عدم تخزين حقل `content` كاملاً كـ `STORED` في `tantivy` (أو قراءة المقتطف عند الطلب من الملف فقط)، مما يقلل حجم الفهرس ويسرّع قراءة النتائج.
- [x] **ترتيب النتائج حسب الأهمية (Boosting):** إعطاء وزن أعلى لتطابق **اسم الملف (`name`)** مقارنة بمحتوى الملف (`content`).

---

## المرحلة 9: النواقص والمشاكل المفتوحة (المراجعة الحالية)
- [x] ربط زر **إلغاء الفهرسة (`cancel_indexing`)** في الواجهة أثناء التشغيل.
- [x] ربط اختيار مسار محول DWG (**`set_dwg_converter`**) من الواجهة.
- [x] تفعيل مراقبة المجلدات التلقائية (**`start_watcher`**) عند بدء التشغيل.
- [x] إضافة لوحة المعاينة (**Preview Pane**) في `docfetcher_page.rs` لعرض نص الملف وتظليل التطابقات.
- [x] إكمال عمليات قائمة الكليك يمين: **فتح في تبويب جديد داخل RustyFiles**، **قص (Cut)**، **مشاركة (Share)**.
- [x] إضافة زر لمسح المجلدات المختارة وإدارة قائمة المجلدات.
- [x] ربط النصوص المتبقية في `docfetcher_page.rs` (`Type: All`, `Size: All`, `Refresh`, `Indexing...`) بدالة `t!(...)`.
- [x] تحسين سرعة استخراج المقتطفات عند وجود ملفات PDF/Office كبيرة في النتائج.

---

## المرحلة 10: تسريع خارق (Ultra-Fast Engine)
- [x] **تخطي الملفات غير المعدّلة (`Incremental Skip`):** فحص `(path, modified_secs, size)` في الفهرس وتخطي الملف إذا لم يتغير.
- [x] **تخزين مؤقت للمقتطفات (`Snippet Cache`):** حفظ آخر مقتطفات مقروءة بالذاكرة لتجنب إعادة قراءة PDF/Office عند كل حرف.
- [x] **فهرسة الدفعات السريعة:** حفظ كل 200 ملف مع تخطي محتوى الملفات غير المدعومة و`>50MB`.
