# ADR-0021: Veritabanı sağlığı (Insights, Health çekirdeği)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Kamil bir "health dashboard" istedi (tabloların vacuum / analyze durumu vb.). Roadmap'te Faz 4 "Performans
içgörüleri" bunu kapsıyordu; bölümler roadmap'te fazlara dağıtıldı: transaction ID wraparound, tablo bakımı ve
çalışan vacuum'lar **Faz 2'ye (Health çekirdeği)** alındı, oturumlar / kilitler / index / replication / genel
göstergeler / `pg_stat_statements` Faz 4'te kaldı. Sebep: wraparound ve bakım sorunları prod'u doğrudan durdurabilir
(wraparound'a yaklaşan bir veritabanı yazmayı reddeder) ve fark edildiklerinde genelde geç kalınmıştır.

## Karar

1. **Ne gösterilir** (`database_health(connection)`, `src-tauri/src/db/health.rs`):
   - Veritabanı: `age(datfrozenxid)`, `mxid_age(datminmxid)`, `autovacuum_freeze_max_age`, autovacuum açık mı,
     replica mı, istatistiklerin sıfırlanma zamanı.
   - Tablo başına (`pg_stat_user_tables` + `pg_class`): tahmini satır ve boyut (`reltuples`, `relpages`), canlı /
     ölü satır, son analyze'dan beri değişen satır, son (auto)vacuum / (auto)analyze ve sayıları, tablo ve TOAST'unun
     XID / multixact yaşı, PostgreSQL formülüyle (`threshold + scale_factor * reltuples`, tablo `reloptions`
     geçersiz kılmalarıyla) autovacuum ve autoanalyze tetik noktaları, tabloda autovacuum kapalı mı.
   - Çalışan vacuum'lar (`pg_stat_progress_vacuum`): faz, taranan heap yüzdesi, autovacuum mu, süre.
   - Vacuum'u geride tutanlar: en eski oturumlar, prepared transaction'lar, xmin tutan replication slot'ları (her
     türden en eski 5); bizim metadata oturumumuz hariç. Oturumun yaşı `backend_xmin` ile `backend_xid`'in eskisidir:
     yazıp READ COMMITTED'da boşta bekleyen bir uygulamanın `backend_xmin`'i yoktur, sadece `backend_xid`'i vardır, ve
     en sık suçlu odur (db-safety-reviewer). Fiziksel replica'nın `hot_standby_feedback`'i walsender'ın
     `backend_xmin`'inde görünür; walsender'lar da listelenir.
2. **Güvenlik kuralları:** Sadece istatistik görünümleri ve kataloglar, ADR-0014'teki read-only metadata
   bağlantısında, tek `READ ONLY REPEATABLE READ` transaction'ında. Kullanıcı tablolarında kilit alınmaz (boyut
   `pg_relation_size` ile değil, `pg_class` tahmininden), tablo taranmaz. `pg_stat_activity`'den **sorgu metni
   alınmaz** (müşteri verisi içerebilir); sadece pid, durum, kullanıcı, uygulama ve transaction başlangıcı. Hiçbir
   şey diske yazılmaz. Rolde `pg_read_all_stats` (`pg_monitor`) yoksa başka kullanıcıların oturumları görünmez;
   ekranda bu söylenir.
3. **Yenileme:** Sekme açılınca bir kez; sonra elle ya da isteğe bağlı otomatik (30 sn / 1 dk / 5 dk, varsayılan
   kapalı). Daha sık yok: prod'u yormamak için. Yenileme sırasında önceki sonuç görünmeye devam eder; aynı anda
   ikinci istek gitmez.
4. **Eşikler** (`src/features/health/assess.ts`, testli): wraparound, 2^31 sınırının %50'si sarı, %75'i kırmızı;
   `autovacuum_freeze_max_age`'i geçmek bilgi (dondurma zamanı gelmiş, normal). Ölü satır: en az 1000 ve oran ≥ %50
   kırmızı; oran ≥ %20 ya da tetik noktasının 2 katı sarı (autovacuum yetişemiyor). Hiç analyze edilmemiş dolu
   tablo ve tetik noktasının 2 katı değişmiş tablo sarı ("stale statistics"). Birkaç satırlık tablolar autoanalyze
   tetik noktasına (varsayılan 50 değişiklik) hiç ulaşmaz; "hiç analyze edilmemiş" sadece tetik noktasını (ve en az
   1000 satırı) geçmiş tablolarda uyarır (ilk native denemede 504 tablolu bir veritabanında 6 yanlış alarm çıktı). Tabloda autovacuum kapalıysa sarı,
   sunucuda kapalıysa kırmızı. Bir saatten eski açık transaction kırmızı, idle in transaction ya da 10 dk'dan eski
   sarı; pasif slot ve prepared transaction sarı. Geride tutanlar ayrıca XID yaşıyla da derecelendirilir (hangisi
   kötüyse): başlangıç zamanı olmayan, takılmış bir slot da wraparound sınırına yaklaşınca kırmızı olur.
5. **Arayüz:** Sol çubuktaki **Insights** tüm bağlantıları listeler; biri bağlantı başına bir **Health** sekmesi
   açar. Sayfanın ilk sorusu "bir sorun var mı?": en üstte en kötüden başlayarak **bulgular listesi** (veritabanı,
   vacuum'u geride tutanlar, tablolar; sorun yoksa tek satır). Altında sade bir **özellik tablosu** (XID / multixact
   yaşı, autovacuum, tablo sayısı, istatistik başlangıcı; durum sadece küçük bir nokta). İlk sürümdeki renkli kenarlı
   büyük rakam kartları Kamil'in geri bildirimiyle kaldırıldı (hazır şablon görüntüsü, uygulamanın yoğun araç diline
   uymuyor). Sonra çalışan vacuum'lar, vacuum'u geride tutanlar ve tablo bakım listesi (varsayılan
   "Needs attention" filtresi, sıralanabilir, en fazla 300 satır çizilir; çift tık yapı sekmesini açar).
   Buradan hiçbir komut (VACUUM, cancel, kill) çalışmaz. Otomatik yenileme **asla bağlantı açmaz**: oturum yoksa
   bekler (bağlantıyı kullanıcı açar). Bir bağlantı düzenlenince ona ait tüm önbellekler (şema, yapı, diyagram,
   sağlık) silinir; eski sunucunun verisi yeni adın altında görünmez. Veritabanı yaşı listedeki en eski tablodan
   belirgin büyükse "en eski nesne muhtemelen bir sistem kataloğu" notu çıkar.

## Değerlendirilen alternatifler

- **Gerçek boyutlar (`pg_total_relation_size`):** Daha doğru, ama her tabloda `AccessShareLock` ister; bekleyen bir
  migration'ın arkasında kuyruğa girer. Tahmin yeterli.
- **Bloat ölçümü (`pgstattuple`):** Tabloyu tarar; prod'da yok. İstatistik tabanlı bloat tahmini Faz 4'te.
- **Sorgu metnini göstermek:** Uzun transaction'ın ne yaptığını anlamaya yardım eder, ama müşteri verisi içerebilir.
  Faz 4'teki oturumlar görünümünde, ekranda gösterilip asla saklanmayacak şekilde ayrıca karar verilecek.
- **Health sonuçlarını zaman serisi olarak saklamak:** Trend gösterir, ama yerel diske prod meta verisi yazar ve
  arka planda sürekli sorgu ister. Şimdilik yok.

## Sonuçlar

- Olumlu: Prod'da güvenle açılabilen, wraparound ve bakım sorunlarını erken gösteren bir ekran.
- Olumsuz / kabul edilen riskler: İstatistikler yaklaşık ve gecikmelidir (açık bir oturum sayaçlarını boştayken
  ~10 sn içinde yazar); sıfırlanmış istatistik "hiç vacuum edilmemiş" gibi görünebilir (kart sıfırlanma zamanını
  gösterir). Yetkisiz rolde açık transaction'lar eksik görünebilir. Eşikler genel kurallardır, her iş yüküne uymaz.
- Takip edilmesi gerekenler: Faz 4'teki bölümler (oturumlar, kilitler, index, replication, genel göstergeler,
  `pg_stat_statements`, bloat tahmini), eşiklerin ayarlanabilmesi.
