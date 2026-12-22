# ADR-0038: Bağlantının veritabanı proxy'sini uygulama başlatır

- **Durum:** Kabul edildi
- **Tarih:** 2026-12-22
- **Karar verenler:** Kamil

## Bağlam

Google Cloud'daki veritabanlarına (AlloyDB, Cloud SQL) doğrudan bağlanılmaz: önce bir auth proxy
(`alloydb-auth-proxy`, `cloud-sql-proxy`) çalıştırılır, o da kullanıcının Google girişiyle sunucuya
şifreli bir bağlantı açıp yerelde bir port dinler. Bugün bu proxy'ler ayrı bir araçla, kabuk alias'ı
olarak başlatılıyor ve Quarry `localhost:<port>`'a bağlanıyor. İki sorun var:

- Kullanıcı önce proxy'yi başlatmayı, sonra kapatmayı hatırlamak zorunda; Quarry bağlantının gerçekte
  nereye gittiğini bilmiyor (`localhost:5705` prod mu?).
- Açılan yerel port, makinedeki her programa açık bir prod kapısıdır (parola yine gerekir).

SSH tünelinde (ADR-0028) aynı sorunu yerel port açmadan çözmüştük.

## Karar

1. **Proxy bağlantının bir ayarıdır** (`Connection.proxy`): tür (`alloydb` | `cloud-sql`), instance adı ve ağ
   (`public` | `private` | `psc`). Grupta durmaz; her veritabanının instance'ı ayrıdır.
2. **Serbest komut yoktur.** Workspace dosyası hiçbir zaman komut satırı vermez. Uygulama bilinen iki
   programdan birini, denetlenmiş instance adıyla kendi kurduğu argümanlarla çalıştırır. Instance adı yalnızca
   belgelenen biçimde kabul edilir (küçük harf, rakam, tire; AlloyDB için
   `projects/…/locations/…/clusters/…/instances/…`, Cloud SQL için `proje:bölge:instance`). Proxy'lerin ortam
   değişkeninden okuduğu ayarlar (`ALLOYDB_*`, `CSQL_PROXY_*`) alt sürece geçirilmez.
3. **Yerel port açılmaz.** Her oturum kendi proxy'sini başlatır; proxy, yalnızca bu kullanıcının girebildiği
   (0700), adı tahmin edilemeyen geçici bir dizindeki Unix soketini dinler (`?unix-socket-path=`). Oturum ve
   onun metadata bağlantısı ile iptal isteği bu soketten geçer. Oturum kapanınca proxy öldürülür ve dizin silinir.
   Proxy ebeveyninin gittiğini fark etmediği için küçük bir bekçinin (`/bin/sh`, sabit betik) altında çalışır:
   bekçi uygulamadan gelen bir boruyu tutar; boru kapanınca (oturum kapanır, uygulama ya da MCP server herhangi
   bir şekilde biter, çökme dahil) proxy'yi öldürür.
4. **TLS'i proxy yapar.** Soket makineden çıkmadığı için oturum ona şifresiz bağlanır; sunucuya giden bağlantıyı
   proxy şifreler ve doğrular. Oturum arayüzde şifreli olarak gösterilir. `caCert` bu yolda kullanılmaz.
5. **Adres tektir.** Proxy'li bağlantıda `host` instance adının kendisi, `port` 5432 olmak zorundadır. Bu hem
   kaydederken hem her bağlanışta denetlenir: dosya uygulama dışında düzenlenip "host şunu söylüyor, proxy başka
   yere gidiyor" hale getirilirse bağlantı açılmaz. Böylece onay pencereleri, History ve audit kaydı bağlantının
   gerçekten gittiği yeri gösterir.
6. **Proxy hedefin parçasıdır.** Korumalı bağlantıda proxy'yi eklemek, kaldırmak ya da değiştirmek isim yazarak
   onay ister ve kayıtlı parolayı düşürür (ADR-0011 ile aynı kural). AI erişim mührü (ADR-0034) proxy'yi içerir:
   dosyada instance değiştirilirse mühür tutmaz. Proxy'siz bağlantıların eski mühürleri geçerli kalır.
7. **SSH bastion ile birlikte kullanılmaz.** Grubu bastion'lı bir bağlantıda proxy varsa bağlantı açılmaz ve
   sebebi söylenir; hangisinin geçerli olacağı tahmin edilmez.
8. **Google girişi kullanıcınındır.** Uygulama `gcloud` girişini yapmaz, kimlik bilgisi saklamaz. Giriş yoksa ya
   da süresi dolmuşsa proxy'nin söylediği hata gösterilir.
9. Read-only katmanları (ADR-0004) aynen geçerlidir: bağlantı hangi yoldan açılırsa açılsın oturum kurulumu,
   sınıflandırıcı ve prod kuralları değişmez.

## Değerlendirilen alternatifler

- **Serbest "bağlanmadan önce çalıştır" komutu:** her tür proxy'yi kapsar. Reddedildi: workspace dosyasına
  yazabilen her şey, prod parolalarına erişen uygulamaya istediği komutu çalıştırtabilir.
- **Proxy'yi rastgele bir yerel TCP portunda başlatmak:** Windows'ta da çalışır, daha basit. Reddedildi: port
  makinedeki her kullanıcıya ve programa açıktır, ve boş port seçmekle proxy'nin onu dinlemesi arasında yarış
  vardır.
- **Port doluysa var olan proxy'yi kullanmak:** kullanıcının elle açtığı proxy ile uyum. Reddedildi: o portu
  kimin dinlediği bilinemez; parola yanlış sürece gidebilir. Elle açılan proxy'ye bağlanmak isteyen, eskisi gibi
  doğrudan `localhost:<port>` bağlantısı kullanır.
- **Proxy yerine Google'ın connector kütüphanesini uygulamaya gömmek:** alt süreç olmaz. Reddedildi: Rust için
  resmi connector yok; kendimiz yazmak IAM ve sertifika yenilemeyi üstlenmek demek.

## Sonuçlar

- Olumlu: tek tıkla bağlantı; proxy bağlantıyla birlikte açılıp kapanır; yerel port yok; bağlantı gerçek hedefini
  (instance) taşır, `localhost:5705` gibi anlamsız bir adres değil.
- Olumsuz / kabul edilen riskler:
  - Unix'e özel. Windows'ta "henüz desteklenmiyor" hatası verir (Ask panelinin Claude Code yolu gibi).
  - Soket aynı kullanıcının diğer programlarına açıktır (dizin adını bulabilirlerse); veritabanı parolası yine
    gerekir. Başka kullanıcılar giremez.
  - Uygulama çökerse proxy bekçi tarafından öldürülür, ama geçici soket dizini silinmeden kalır (boş, 0700).
  - Program bilinen kurulum dizinlerinde, sonra PATH'te aranır; oraya yazabilen biri sahte bir proxy koyabilir
    (Claude Code ve ssh için de geçerli olan risk).
  - Yalnızca parola ile giriş. Proxy'nin otomatik IAM girişi (`--auto-iam-authn`) yok.
  - Her oturum (konsol, Ask paneli, MCP server) kendi proxy sürecini başlatır.
- Takip edilmesi gerekenler: IAM ile giriş; başka proxy türleri (her biri bu ADR'deki kurallarla, kendi argüman
  denetimiyle eklenir); Windows desteği (adlandırılmış kanal ya da izinli TCP).

## İnceleme (db-safety-reviewer, 2026-12-22)

Sağlam bulunanlar: argüman enjeksiyonu (her yol `Proxy::start` içindeki denetimden geçer), read-only katmanları,
parola ve mühür kuralları, TLS, bastion reddi, arayüz kopyasının arka uçla uyumu.

Düzeltilenler:
- **Yüksek:** `host == instance` yalnızca kaydederken denetleniyordu; dışarıdan düzenlenen dosya `host: dev` gösterip
  prod instance'ına gidebiliyordu. Artık her bağlanışta denetleniyor.
- **Orta:** uygulamadan normal çıkışta proxy yetim kalabiliyordu (`Drop` çalışmıyor). Bekçi eklendi.
- **Düşük:** bağlantı hatasında sürücünün mesajı proxy'nin son satırıyla değiştiriliyordu; artık ikisi birlikte.

Kabul edilen: kullanıcının yazabildiği bir kurulum dizinine (`/opt/homebrew/bin`) konan sahte proxy parolayı
alabilir; workspace dosyasından tek başına ulaşılamaz.
