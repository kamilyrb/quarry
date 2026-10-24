# ADR-0024: Yazma onayında tahmini etkilenecek satır sayısı

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Riskli bir statement'ın (WHERE'siz UPDATE / DELETE, staging'de yazma) ve prod'da unlock edilmiş her yazmanın onayı
statement'ı ve nedeni gösteriyordu ama **ne kadar veriye dokunacağını** göstermiyordu. "Bu 3 satır mı, 3 milyon mu?"
sorusu onayın en önemli bilgisi. Roadmap Faz 2: "Tahmini etkilenecek satır sayısı — EXPLAIN tahmini, kesin sayı
değil; UI bunu tahmin olarak söylemeli".

## Karar

1. **Ne zaman:** Konsolun onay dialogu bir `write` statement için açıldığında, otomatik. Sadece tek bir `INSERT`,
   `UPDATE`, `DELETE`, `MERGE` ya da yazan CTE içeren `SELECT` için; `TRUNCATE`, `DO`, `CALL`, `COPY`, DDL için tahmin
   yok (planlanamazlar).
2. **Nasıl** (`estimate_rows`, `src-tauri/src/db/estimate.rs`): `EXPLAIN (FORMAT JSON) <statement>` — **`ANALYZE`
   yok**, statement planlanır ama asla çalıştırılmaz. İlk `ModifyTable` düğümünün girdisinin `Plan Rows` değeri
   (ModifyTable `RETURNING` olmadan 0 gösterir). Girdi, `Parent Relationship = Outer` olan çocuktur: alt sorgu ve CTE
   InitPlan'ları `Plans`'ta önce gelir ve onları almak `DELETE … WHERE id > (SELECT min(id) …)` için 100.000 satırlık
   bir silmede "1 satır" gösteriyordu (db-safety-reviewer). Outer çocuk yoksa sayı değil "tahmin yok". Kullanıcının **kendi oturumunda** çalışır (adlar onun `search_path`'iyle
   çözülsün diye), ama kendi `BEGIN READ ONLY … ROLLBACK` transaction'ında: `statement_timeout` 5 sn, `lock_timeout`
   1 sn, ayarlar normal okumalardaki gibi doğrulanır (ADR-0011). Sonrasında okumalardaki gibi advisory lock kontrolü
   yapılır: planlama sırasında çalışan yanlış etiketli IMMUTABLE / STABLE kullanıcı kodu bir advisory lock aldıysa
   kilit ROLLBACK'ten sonra da kalır; bırakılır ve hata olarak bildirilir. Planlama `UPDATE` / `DELETE` için tabloda kısa bir
   `ROW EXCLUSIVE` kilidi alır; bekleyen bir kilit varsa 1 sn'de vazgeçilir ve "tahmin yok" denir.
3. **Kullanıcının transaction'ına dokunulmaz:** read-write oturumda kullanıcı `BEGIN` ile bir transaction açmış
   olabilir; bizim `ROLLBACK`'imiz onu bitirirdi. Önce tek bir simple-protocol mesajıyla
   `now() = statement_timestamp()` kontrol edilir (transaction'ın ilk komutunda eşittir, açık bir blok içinde değildir;
   iptal edilmiş transaction'da sorgu hata verir). Eşit değilse tahmin yapılmaz ("a transaction is open").
   Read-only oturumlar zaten transaction açık bırakmaz.
4. **Gösterim:** "Planner estimate: about N row(s) matched by this statement." ve hemen yanında "not an exact
   count; ON DELETE / ON UPDATE CASCADE, trigger ve rule'ların değiştirdiği satırlar dahil değil; statement
   çalıştırılmadı". ("will be changed" ilk sürümdeydi; cascade yüzünden fazla iddialı bulundu.) 1000 ve üstü uyarı rengiyle. Tahmin yoksa nedeni (açık transaction,
   kilit / zaman aşımı, hata). Tahmin onayı, onay metnini ya da çalıştırılacak statement'ı **değiştirmez**; sadece
   bilgi.

## Değerlendirilen alternatifler

- **Kesin sayım (`SELECT count(*) … WHERE …`):** Doğru, ama büyük tabloda prod'u tarar; WHERE'deki ifadeler gerçekten
  çalışır (volatile fonksiyonlar dahil); ve sayı ile yazma arasında veri değişebilir. Tahmin hızlı ve yan etkisiz.
- **`EXPLAIN ANALYZE` bir rollback'li transaction'da:** Kesin sayı verir ama yazmayı **gerçekten çalıştırır**
  (trigger'lar, sequence'lar, dış etkiler). Kesinlikle hayır.
- **Metadata bağlantısında çalıştırmak:** Kullanıcının oturumunu hiç kullanmaz; ama `search_path` sabit
  (`pg_catalog, pg_temp`) olduğu için niteliksiz tablo adları çözülmez ve oturuma özgü ayarlar (ör. `SET ROLE`'süz rol)
  farklı plan verebilir.

## Sonuçlar

- Olumlu: Onay anında ölçek görünür; WHERE'si yanlış bir UPDATE'in "184.000 satır" demesi kazayı önler.
- Olumsuz / kabul edilen riskler: Tahmin istatistiklere bağlıdır; hiç analyze edilmemiş ya da çarpık dağılımlı
  tabloda çok yanılabilir (ekranda "tahmin" deniyor); planner 1'in altında tahmin vermez; birden çok yazan CTE'de
  sadece ilki sayılır. Planlama sırasında STABLE / IMMUTABLE fonksiyonlar (selectivity tahmini, INSERT kolon
  default'ları) değerlendirilebilir: read-only okumalarda zaten izin verilen davranışla aynı (ADR-0011), ama burada
  read-only modun engelleyeceği bir yazma için ve sadece onay dialogu açıldığı için (kullanıcı iptal etse bile) olur;
  yanlış etiketli kullanıcı kodunun rollback'te geri alınmayan etkileri (ör. `pg_terminate_backend`, dblink) kabul
  edilen risktir. Planlama hedef tabloda ve index'lerinde `ROW EXCLUSIVE` alır (yetki kontrolünden önce; yetkisiz
  rol de kısa süre alır), en fazla 1 sn bekler, planlama süresince (en fazla 5 sn) `SHARE` ve üstü kilitlerle
  çakışır; hot standby'da "tahmin yok" döner. Stop tahmini kesmez; 5 sn'lik zaman aşımı sınırlar ve arkasında
  bekleyen onaylı bir yazma en fazla ~6 sn gecikebilir.
- Takip edilmesi gerekenler: tahminin onaydan sonra gerçek etkilenen satırla karşılaştırılıp gösterilmesi, kayıtlı
  sorguların açma dialogunda da tahmin.
