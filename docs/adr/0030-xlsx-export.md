# ADR-0030: XLSX export

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-30
- **Karar verenler:** Kamil

## Bağlam

Faz 2'nin export maddesinde sadece XLSX kalmıştı (ADR-0025 bağımlılık gerektirdiği için ertelemişti). XLSX ikili bir
zip dosyası: frontend'deki saf metin formatları (`formats.ts`) gibi üretilemez, ve ADR-0027'nin "All rows" akışında
satırlar uygulamada tutulmadan dosyaya gitmeli. Excel'in kendi sınırları var (1.048.576 satır, 16.384 kolon, hücre
başına 32.767 karakter, 15 anlamlı basamak) ve `=` ile başlayan metinler CSV'de olduğu gibi formül olarak
yorumlanabilir.

## Karar

1. **Üretim Rust'ta**, `rust_xlsxwriter` (MIT / Apache-2.0, `constant_memory` özelliği) ile, `src-tauri/src/xlsx.rs`.
   Tek sayfa ("Result"), kalın ve dondurulmuş başlık satırı.
2. **İki yol, aynı yazıcı:**
   - Yüklü satırlar: `export_xlsx(dosya adı önerisi, kolonlar, satırlar)` komutu. Çalışma kitabı **dialogdan önce**
     kurulur; Excel'in tutamayacağı bir değer varsa dialog hiç açılmaz.
   - All rows: `export_all`'a `Xlsx` formatı. Sorgu ADR-0027'deki gibi READ ONLY transaction'da, aynı ayar
     doğrulaması ve volatile kontrolüyle yeniden çalışır. Kolonlar **konumla** adlandırılır
     (`… AS socviewer_row(socviewer_c1, …)`; tekrar eden ya da `?column?` adlar sorun olmaz). Grid decoder'ının
     kayıpsız çözdüğü tipler (bool, tamsayılar, float, numeric, metin tipleri, json/jsonb, uuid) olduğu gibi gelir;
     **diğer her tip** (bytea, tarih / saat, diziler, range, geometrik, bilinmeyen tipler…) sunucuda `::text`'e
     çevrilir. Böylece "All rows"ta `<tip>` yer tutucusu, bytea önizlemesi ya da kapsam dışı tarih bozulması olmaz.
     Satırlar constant-memory modunda isimsiz geçici dosyaya (sistem temp dizini, 0600, açılır açılmaz silinmiş)
     akar, bellekte tutulmaz. Zip sıkıştırması **transaction kapandıktan sonra** ve async runtime dışında
     (`spawn_blocking`) yapılır: prod'da snapshot ve kilitler sıkıştırma süresince tutulmaz. Okuma sırasında Stop'a
     basıldıysa dosya yazılmaz.
3. **Hücre tipleri:** boolean ve JSON sayıları Excel sayısı / boolean'ı; `int8`, `numeric`, `money` sadece en fazla 15
   anlamlı basamakla tam ifade edilebiliyorsa sayı, değilse metin (kesinlik kaybı yok). Tarih / saat dahil diğer her
   şey **metin hücresi** (constant-memory'de satır içi metin): hiçbir değer formül olmaz, saat dilimi yorumu
   yapılmaz. NULL boş hücre; dizi / JSON metni. Boş metin (`''`) de boş hücre olur (Excel ayırt etmez; dialog söyler).
4. **Sınırlar sessizce kesilmez:** 1.048.575'ten fazla veri satırı, 16.384'ten fazla kolon ya da 32.767 karakteri
   aşan bir hücre export'u **hata ile durdurur** (kolon adı söylenir, CSV önerilir); yarım dosya kalmaz.
5. **Dosya:** ADR-0025'teki `PrivateFile` (0600, tamamlanınca hedefin yerine taşınır, symlink izlenmez). Zip'in geri
   dönüp yazabilmesi için `PrivateFile` artık `Write + Seek`.
6. **UI:** formatlardan biri "Excel". Önizleme aynı satırların TSV'si; "Copy" kapalı (ikili format); başlık satırı her
   zaman var; dialog tip kurallarını ve sınırları tek notla söyler. Tarayıcıdaki mock backend XLSX yazmaz, sadece yolu
   bildirir.

## Değerlendirilen alternatifler

- **Frontend'de üretmek (SheetJS vb.):** Yüklü satırlar için kolay; ama "All rows" yine Rust'ta gerekir (iki ayrı
  yazıcı), büyük ikili içerik IPC'den geçer ve SheetJS'in npm'deki sürümü bakımsız / lisansı değişti.
- **`xlsxwriter` (libxlsxwriter C bağlaması):** Olgun, ama C derleme zinciri ve cross-platform derleme yükü.
- **Tarihleri Excel tarih hücresi yapmak:** Excel'de filtrelenebilir olur; ama `timestamptz` için saat dilimi
  seçmek, `infinity` / BC tarihler ve Excel'in 1900 öncesini desteklememesi gibi sessiz bozulma yolları açar. Metin
  olarak kalır; gerekirse sonra ayrı bir seçenek.
- **Sınırı aşınca kesmek ve uyarmak:** Kullanıcı uyarıyı kaçırırsa eksik veriyle iş yapar; hata daha güvenli.

## Sonuçlar

- Olumlu: Excel'e doğrudan açılan, tipli ve formül içermeyen dosya; "All rows" da destekli; dosya izinleri ve
  atomik yazma diğer formatlarla aynı.
- Olumsuz / kabul edilen riskler: Yeni bağımlılık (`rust_xlsxwriter` + `zip`, `tempfile`). Tarihler metin. Excel'in
  satır sınırını aşan sonuçlar XLSX olarak alınamaz. Yüklü satır yolunda bytea yine 256 baytlık önizleme (dialog
  ADR-0025'teki gibi uyarır), çözülemeyen tipler `<tip>`. Constant-memory geçici dosyası isimsiz olsa da export
  süresince diskte şifresiz durur (kullanıcının temp dizini, 0600). `rust_xlsxwriter` constant-memory yazımında
  disk hatalarında panic eder (`expect`); release'te `panic = "abort"` olduğu için **temp dizini dolarsa uygulama
  kapanır** ve hedefin yanında boş bir `.part` dosyası kalabilir (veritabanına etkisi yok: bağlantı düşünce sunucu
  geri alır). Upstream düzeltilene kadar kabul edildi.
- Takip edilmesi gerekenler: İsteğe bağlı tarih hücreleri; kolon genişliği / autofit (constant-memory'de sınırlı);
  `rust_xlsxwriter`'ın disk hatasında panic etmemesi (upstream) ya da öncesinde boş alan kontrolü.
