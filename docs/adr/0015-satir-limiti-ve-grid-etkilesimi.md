# ADR-0015: Satır limiti, "daha fazla getir" ve grid etkileşimi

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0011 sonuçları sabit 1000 satırla sınırladı, ADR-0013 sayfalamayı sonraya bıraktı. 1000'den fazla satıra bakmak
gerekiyor; ama gerçek sayfalama (açık cursor'dan sonraki sayfaları okumak) prod'da transaction'ı ve snapshot'ı sayfalar
arasında açık tutmak demek. Grid'de kolon genişliği ayarı ve kopyalama da yoktu.

## Karar

1. **Sorgu başına satır limiti:** konsolda 100 / 1.000 (varsayılan) / 10.000 / 100.000 seçilir; backend limiti
   `1..=100.000` aralığına sıkıştırır (`MAX_ROW_LIMIT`; her satır IPC'den JSON olarak geçip webview belleğinde durur).
   Read-only'de portal en fazla `limit + 1` satır ister; sunucu fazlasını üretmez.
2. *(ADR-0027 ile genişletildi: SELECT'ler artık her oturumda read-only bir transaction'da yeniden çalıştırılarak
   sayfalanır ve tamamı export edilir.)* **"Daha fazla getir" = daha yüksek limitle yeniden çalıştırma**, cursor değil. Sonuç kesildiğinde bir sonraki limit
   önerilir. Bu buton **sadece read-only oturumda çalışmış ve oturumu hâlâ read-only olan `read` statement'larında**
   çıkar: sadece orada backend volatile fonksiyon kontrolünü de yaptı (ADR-0011), yani yeniden çalıştırmak bir yan etkiyi
   tekrarlayamaz. Read-write'ta hem `DELETE ... RETURNING` gibi bir yazmanın sonucu kesilebilir, hem de "okuma" görünen
   bir `SELECT purge()` volatile bir fonksiyonu çağırıyor olabilir (db-safety-reviewer). Orada kullanıcı limiti yükseltip
   bilinçli olarak Run'a basar. Yeniden çalıştırma onay kurallarından da (ör. staging/prod'da yan etkili fonksiyon) yeniden
   geçer; limit ancak çalıştırma gerçekten başladığında değişir. UI bunun bir yeniden çalıştırma olduğunu söyler
   ("Run again with up to N rows"); veri iki çalıştırma arasında değişmiş olabilir.
3. **Kolon genişlikleri sabit:** her sonuçta başlık ve ilk 200 satırdan bir kez ölçülür (48–480 px); kaydırırken
   zıplamaz. Başlık kenarından sürüklenerek değişir, çift tıkla tüm satırlara göre sığdırılır. Yeni sonuç yeni ölçüm
   ve boş seçimle başlar.
4. **Seçim ve kopyalama:** hücreye tık hücreyi, satır numarasına tık satırı seçer; ok tuşları gezinir; ⌘C / Ctrl+C
   hücreyi düz metin, satırı TSV olarak kopyalar (sekme, satır sonu veya tırnak içeren değerler tırnaklanır,
   NULL `NULL` olarak). Uzun değerler ekranda 300 karakterde kesilir ama tam haliyle kopyalanır.

## Değerlendirilen alternatifler

- **Gerçek sayfalama (açık cursor):** Tutarlı sayfalar, az yeniden iş; ama prod'da açık transaction ve snapshot
  (vacuum'u ve replikasyonu bekletir), `idle_in_transaction_session_timeout` ile çakışır. Read-only oturumun her
  statement'ı kendi transaction'ında çalıştırma kuralını (ADR-0011) bozar. Şimdilik reddedildi.
- **OFFSET ile sonraki sayfa:** Her sayfa sorguyu baştan çalıştırır, ORDER BY yoksa sonuç tutarsız. Reddedildi.
- **Limitsiz ("No limit"):** Mockup'ta vardı; 100.000 üstü satırlar webview'i dondurur. Üst sınır 100.000.

## Sonuçlar

- Olumlu: Prod'da transaction açık kalmadan büyük sonuçlara bakılabiliyor; yazmalar yanlışlıkla tekrarlanamıyor.
- Olumsuz / kabul edilen riskler: "Daha fazla getir" sorguyu yeniden çalıştırır (maliyet ve tutarlılık). Read-write'ta
  satır limiti sunucunun işini azaltmaz (ADR-0011).
- Takip edilmesi gerekenler: export (CSV/JSON/SQL, Faz 2) tam sonucu sunucudan akıtarak yapmalı, grid'deki satırlarla
  sınırlı kalmamalı; çoklu hücre / aralık seçimi; hücre görüntüleyici (uzun JSON/metin).
