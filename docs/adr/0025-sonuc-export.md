# ADR-0025: Sonuç setini dışa aktarma (export)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Faz 2: "Export: CSV, JSON, SQL INSERT, Markdown, XLSX". Sonuçlar şimdiye kadar sadece hücre / satır kopyalanarak
dışarı alınabiliyordu. Export müşteri verisini diske yazar; dosyanın nereye yazılacağını kimin belirlediği bir
güvenlik sorusu.

## Karar

1. **Kapsam:** Konsolun **o an tuttuğu sonuç** (grid'deki satırlar). Sunucuya yeni sorgu gitmez. Sonuç satır
   limitiyle kesildiyse dialog bunu söyler ("only the N rows that were fetched"); tümünü almak için limit artırılıp
   yeniden çalıştırılır.
2. **Formatlar** (`src/features/export/formats.ts`, testli): CSV ve TSV (RFC 4180; ayırıcı, tırnak ya da satır sonu
   içeren alan tırnaklanır; NULL boş alan; başlık satırı isteğe bağlı), JSON (satır başına nesne; aynı adlı kolonlar
   `a`, `a_2`; int8 / numeric grid'deki gibi string, kesinlik kaybı olmasın), Markdown (`|` ve satır sonu kaçışlı;
   NULL yazılır), SQL INSERT (satır başına bir INSERT; tablo adı sorgunun `FROM`'undan tahmin edilir, düzenlenebilir;
   değerler tırnaklı literal, PostgreSQL kolon tipine çevirir; diziler PostgreSQL dizi literal'i). XLSX şimdilik yok
   (bağımlılık gerektirir).
3. **Kayıplı kolonlar:** Grid `bytea`'yı ilk 256 baytın önizlemesi olarak, çözemediği tipleri `<tip>` olarak tutar.
   Bu kolonlar varsa dialog adlarını söyler ("not exported in full").
4. **Kaydetme:** `export_to_file(önerilen ad, içerik)` komutu native "Kaydet" dialogunu **Rust tarafında** açar
   (`tauri-plugin-dialog`, sadece Rust API'si; webview'a dialog ya da dosya sistemi izni verilmez) ve kullanıcının
   seçtiği yere yazar. Webview'dan gelen ad sadece öneridir (dizin kısmı atılır). Böylece webview hiçbir zaman keyfi
   bir yola yazamaz. Dosya `0600` izinle oluşturulur. Prod verisinde dialog dosyanın kişisel veri içerebileceğini
   hatırlatır. "Copy" aynı metni panoya koyar.
5. Export audit'e yazılmaz (okuma, yazma değil) ve geçmişe girmez.

## Değerlendirilen alternatifler

- **Sunucu tarafında tam export (`COPY … TO STDOUT` akışı):** Limitsiz ve büyük tablolarda verimli; ama çalıştırıcıya
  COPY alt protokolü eklemek demek (şu an bilerek desteklenmiyor, ADR-0011) ve prod'da uzun süren bir okuma. Ayrı bir
  iş olarak düşünülecek.
- **`tauri-plugin-fs` + JS'ten kaydetme dialogu:** Standart yol, ama webview'a bir yola yazma yetkisi vermek gerekir;
  bir XSS bu yetkiyle her yere yazabilirdi. Dialog ve yazma Rust'ta tek komutta.

## Sonuçlar

- Olumlu: Sonuçlar beş formatta kopyalanır ya da kaydedilir; dosya yolu her zaman kullanıcının seçimi.
- Olumsuz / kabul edilen riskler: Export grid'deki satırlarla sınırlı (en fazla 100.000); bytea ve bilinmeyen tipler
  tam değil (uyarılır). İçerik IPC üzerinden tek string olarak gider; çok büyük sonuçlarda bellek kullanımı artar.
  Kaydedilen dosyanın sonrasında nereye gittiği kullanıcının sorumluluğunda.
- Takip edilmesi gerekenler: XLSX, sunucu tarafı tam export, yapı sekmesinden / Health listesinden export.
