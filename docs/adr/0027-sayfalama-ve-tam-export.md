# ADR-0027: Sonuçlarda sayfalama ve tüm satırları export

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Native denemede Kamil 1.000 satırdan sonrasını göremediğini ve export'un sadece yüklü satırları verdiğini söyledi;
DataGrip'te sonuçlar sayfa sayfa gezilir ve export sorgunun tamamını verir. ADR-0015 "daha fazla getir"i sadece
read-only oturumlarla sınırlamıştı: bir okumayı yeniden çalıştırmak, içinde gizli bir yan etki varsa onu tekrarlar
(ör. volatile bir kullanıcı fonksiyonu çağıran `SELECT`).

## Karar

1. **Yeniden çalıştırma her zaman read-only:** Sayfa ve tam export, kullanıcının tek `SELECT`'ini (sınıflandırıcıya
   göre `read` **ve** ayrıştırma ağacının tepesi `SelectStmt`: `VALUES`, `TABLE`, `WITH … SELECT` dahil; yazan CTE,
   `FOR UPDATE`, `SELECT INTO`, `SHOW`, `EXPLAIN` hariç) bir alt sorgu olarak yeniden çalıştırır, ve bunu read-write
   oturumda da read-only oturumlardaki okuma yoluyla yapar: `READ ONLY` transaction, doğrulanmış ayarlar, volatile
   kullanıcı kodu kontrolü (ADR-0011), rollback, advisory lock kontrolü. Gizli yazmalar ve sequence değişiklikleri
   tekrar olmaz, hata verir (`nextval()` "read-only transaction" hatası verir). STABLE / IMMUTABLE diye yanlış
   etiketlenmiş bir fonksiyonun içindeki volatile çağrı (advisory lock, `pg_terminate_backend`, dblink) yine
   çalışabilir: read-only okumalarda zaten kabul edilen risk; burada read-write oturumlarda da her sayfa ve export'ta
   (db-safety-reviewer: **azaltıldı, tamamen kapanmadı**). Kullanıcının açtığı bir transaction içindeyse hiç başlamaz.
2. **Sayfalama:** `SELECT * FROM (\n<statement>\n) AS socviewer_page OFFSET n LIMIT m+1` (satır sonları bir sondaki
   `--` yorumunun parantezi yutmasını engeller). Sayfa boyutu konsolun satır limiti. Sonuç panelinde "Rows a–b; more
   rows exist", ilk / önceki / sonraki düğmeleri; satır numaraları ofsetle devam eder. Her sayfa sorguyu yeniden
   çalıştırır: arada veri değişmiş olabilir, `ORDER BY` yoksa sıra kararlı değildir (DataGrip ile aynı). Bekleyen grid
   değişikliği varken sayfa değişmez.
3. **Tüm satırları export:** Export dialogunda "Loaded rows / All rows" (sonuç kesildiyse ya da ilk sayfa değilse
   varsayılan "All rows"). Aynı read-only yolla, satırlar ne grid'e ne belleğe yüklenmeden Rust'ta doğrudan dosyaya
   akar: CSV / TSV PostgreSQL'in `COPY (…) TO STDOUT WITH (FORMAT csv, …)` akışıyla (sunucunun kendi metin biçimi,
   limitsiz), JSON `pg_catalog.row_to_json(…)` satırlarından bir dizi olarak. Markdown ve SQL INSERT yüklü satırlarla
   kalır. Dosya yolu ADR-0025'teki gibi Rust'ta açılan native kaydet dialogundan. Veri önce hedefin yanında yeni,
   `0600` izinli gizli bir dosyaya yazılır ve sadece tamamlanınca hedefin yerine taşınır: başarısız bir export yarım
   dosya bırakmaz ve üzerine yazılacak eski dosyayı silmez, var olan bir dosyanın gevşek izinleri devralınmaz, hedefteki
   bir symlink takip edilmez (bu ADR-0025'teki kaydetmeye de uygulandı). `statement_timeout` export için 1 saat,
   **prod'da 5 dakika**: bir saatlik okuma tablolarının kilidini tutar (arkasında bekleyen bir migration herkesi
   bloklar) ve vacuum'u geride tutan bir snapshot açar. "Stop" iptal eder; export sürerken oturum meşguldür.
4. Yeniden çalıştırmalar geçmişe ve audit'e yazılmaz (aynı okumanın tekrarı, yazma değil).

## Değerlendirilen alternatifler

- **Açık cursor ile sayfalama:** Sorguyu bir kez çalıştırır ve tutarlı sayfalar verir; ama sayfalar arasında bir
  transaction ve snapshot'ı açık tutar (prod'da vacuum'u geride tutar, idle-in-transaction zaman aşımına takılır).
- **Tümünü grid'e yüklemek:** Basit; ama milyonlarca satır webview belleğini doldurur (ADR-0015'in 100.000 sınırı).
- **Export'u frontend'de sayfa sayfa toplamak:** Bellek ve IPC yükü, ve her sayfa ayrı bir sorgu (tutarsız sonuç).

## Sonuçlar

- Olumlu: Büyük sonuçlar gezilebilir ve tamamı export edilebilir; yeniden çalıştırma tüm oturumlarda gizli yazma ve
  sequence yan etkilerine karşı korunur.
- Olumsuz / kabul edilen riskler: Export'ta boyut sınırı yok (disk dolabilir); advisory lock kontrolü export
  bittikten sonra yapılır. Her sayfa sorguyu yeniden çalıştırır (pahalı sorguda yavaş, sonuçlar arasında
  kayabilir); büyük `OFFSET` sunucuda o kadar satırı atlamak için okur. Volatile kullanıcı fonksiyonu çağıran bir
  `SELECT` sayfalanamaz / tam export edilemez (bilinçli). Uzun bir export konsolun oturumunu meşgul eder.
- Takip edilmesi gerekenler: toplam satır sayısı (isteğe bağlı `count(*)`), export ilerleme göstergesi, XLSX.
