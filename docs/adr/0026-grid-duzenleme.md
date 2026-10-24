# ADR-0026: Sonuç grid'inde düzenleme

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Faz 2: "Grid'de düzenleme, bekleyen değişiklikler, SQL önizleme — PK yoksa düzenleme kapalı". Grid'den veri
değiştirmek konsoldan SQL yazmaktan çok daha kolay, bu yüzden prod'da kazaya da daha açık. Kamil'in kararları:
prod'da **sadece write unlock açıkken**; ilk sürümde **düzenle + sil + ekle**.

## Karar

1. **Ne düzenlenebilir:** Konsolda çalışmış bir `read` sonucu; tüm kolonları tek bir tablodan gelen (PostgreSQL
   protokolünün RowDescription'ındaki `table_oid` / `column_id` ile, tahmin yok), hiçbir kolonu iki kez içermeyen,
   tablosu düz ya da partitioned tablo olan (view vb. değil), primary key'i olan ve PK'nin tüm kolonlarını içeren
   sonuç. PK kolonlarının tipi metin hâlinden tam karşılaştırılabilir olmalı (int2/4/8, numeric, text, varchar, char,
   uuid, date, bool, name; ya da bunlar üzerine domain). Generated ve `GENERATED ALWAYS AS IDENTITY` kolonlar ile
   grid'in önizleme olarak tuttuğu kolonlar (`bytea`, çözülemeyen tipler) yazılamaz. Düzenlenemeyen sonuçta neden
   şeritte yazar (ör. "production is locked. Unlock writes to edit").
2. **Erişim:** read-write oturum; prod'da write unlock açıkken (database adı yazılarak). Read-only (prod olmayan,
   isteğe bağlı) oturumda kapalı. Bekleyen değişiklik varken başka statement çalıştırılamaz (önce uygula ya da vazgeç).
3. **SQL'i backend kurar** (`src-tauri/src/db/edit.rs`): frontend sadece tablo oid'i, kolon numaraları ve metin
   değerleri gönderir. Tablonun nitelikli adı, kolon adları, tipleri ve PK, yazma transaction'ının **içinde**
   katalogdan okunur. Değerler bind parametresidir: `CAST(CAST($n AS pg_catalog.text) AS <tip>)`. Cast hedefi
   kolonun **uzunluk sınırı olmayan** tipidir, iç adıyla şema-nitelikli (`pg_catalog.varchar`): `varchar(3)`'e açık
   cast değeri sessizce keserdi, kolon ataması ise "value too long" hatası verir (db-safety-reviewer). Domain'ler temel
   tipe cast edilir (domain kontrolleri atamada çalışır); `bit` → `varbit`. Karşılaştırmalar
   `OPERATOR(pg_catalog.=)` ile, kullanıcının search_path'indeki bir operatör araya giremez. Düz tablolarda `ONLY`
   (kalıtımla gelen alt tablo satırına dokunulmaz).
4. **Güvenlik kontrolleri:** Her UPDATE / DELETE satırı tam PK ile bulur (NULL'suz). Her statement `RETURNING` ile
   **tam olarak 1 satır** döndürmeli. UPDATE'te değiştirilen her hücrenin **yüklenen değeri hâlâ aynı olmalı**
   (iyimser eşzamanlılık): tam tiplerde tip karşılaştırması, jsonb / json / enum'da metin karşılaştırması; eski değer
   gönderilmezse istek reddedilir. Karşılaştırılamayan tipler (timestamptz, float, interval, diziler…) için kontrol
   yoktur; uygulama dialogu bunu kolon adlarıyla söyler. Biri bozulursa **hiçbir şey uygulanmaz** (tek transaction).
5. **Önizleme ve uygulama:** "Review & apply" backend'in kurduğu statement'ları literal'lerle gösterir; uygulama bu
   önizlemeyi geri gönderir ve şimdi kurulan statement'lar farklıysa (tablo bu arada değiştiyse) reddedilir. Hepsi tek
   transaction'da (`statement_timeout` / `lock_timeout` ayarlı), kullanıcının açtığı bir transaction içindeyse hiç
   başlamaz. Prod'da: unlock tekrar kontrol edilir, her statement çalışmadan önce audit'e yazılır (fail closed),
   sonra tek bir sonuç kaydı; ardından oturum, unlock edilmiş yazmadaki gibi yeni bir bağlantıyla değiştirilir.
   ADR-0016'daki "her yazma kendi transaction'ında, tek statement" kuralından bilinçli sapma: grid değişiklikleri
   bir **parti** olarak tek transaction'da ve tek onayla uygulanır; atomiklik ve audit eksiksizliği korunur.
6. **Sonuç:** Uygulanan satırlar `RETURNING` ile döner ve grid'de yerinde güncellenir (default'lar, trigger'ların
   değiştirdikleri dahil); silinenler kalkar, eklenenler sona eklenir. Her statement geçmişe yazılır (ADR-0018
   maskeleme kuralları geçerli).
7. **Arayüz:** çift tık ya da Enter ile hücre düzenleme (Enter kaydet, Esc vazgeç, ⌘⌫ NULL), satır numarası seçip ⌫
   ile silme işareti (tekrar ⌫ geri alır), "+ Row" ile yeni satır (dokunulmayan hücreler DEFAULT). Değişen hücre sarı,
   silinecek satır üstü çizili kırmızı, yeni satır yeşil.

## Değerlendirilen alternatifler

- **SQL'i frontend'de üretip konsol yolundan çalıştırmak:** Mevcut güvenlik katmanlarını kullanır, ama her statement
  ayrı onay / ayrı transaction olur (kısmi uygulama), tip ve adlar frontend'in tahminine kalır.
- **`ctid` ile satır bulmak:** PK gerektirmez; ama ctid bir UPDATE / VACUUM FULL ile değişir, yanlış satıra yazma riski.
- **Satırın tüm kolonlarıyla eşleştirmek (PK'siz tablolar):** Kopya satırlarda birden fazla satıra dokunur. PK zorunlu.

## Sonuçlar

- Olumlu: DataGrip benzeri düzenleme, ama prod'da unlock + ad + audit ile; kısmi uygulama ve sessiz kesme yok;
  eşzamanlı değişiklik çoğu tipte yakalanır.
- Olumsuz / kabul edilen riskler: Karşılaştırılamayan tiplerde eşzamanlı değişiklik üzerine yazılabilir (dialog
  uyarır). Parti tek onayla uygulanır (her yazma için ayrı ad yazılmaz). Trigger'lar ve kurallar normal yazmadaki gibi
  çalışır. Satır seviyesi güvenlik (RLS) bir satırı gizlerse değişiklik "1 satır değil" diye reddedilir.
- Takip edilmesi gerekenler: yapıştırma ile çok hücre düzenleme, karşılaştırılamayan tipler için xmin tabanlı kontrol,
  yapı sekmesinden "tabloyu aç ve düzenle".
