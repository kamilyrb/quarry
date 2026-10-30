# ADR-0029: Bağlantı başına özel CA sertifikası (TLS)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-30
- **Karar verenler:** Kamil

## Bağlam

ADR-0011'den beri localhost dışındaki hostlarda TLS zorunlu ve sertifika sistemin güvendiği CA'lara göre doğrulanıyor.
Yönetilen veritabanlarının çoğu (AWS RDS, Cloud SQL, Azure, şirket içi PKI) sistemde olmayan bir CA ile imzalı
sertifika sunar. Bu yüzden bu sunuculara hiç bağlanılamıyordu. Doğrulamayı kapatmak (`sslmode=require` gibi)
seçenek değil: prod şifresi sertifikası doğrulanmamış bir sunucuya gitmemeli.

## Karar

1. **Bağlantı başına bir PEM dosyası** (`Connection.caCert`, workspace JSON'da yol olarak). Dosya birden çok sertifika
   içerebilir (bundle); hepsi okunur. Dialog'un Safety sekmesinde alan + native "Choose…" dosya seçici (Rust tarafında
   açılır).
2. **Sabitleme, ekleme değil:** CA seçilince **sadece o dosyadaki CA'lara** güvenilir; sistem kökleri devre dışı
   (`disable_built_in_roots`). db-safety-reviewer üç platformda da kontrol etti:
   - Linux (OpenSSL): store boşaltılıp sadece kullanıcının sertifikaları eklenir.
   - macOS: `SecTrustSetAnchorCertificatesOnly`.
   - Windows (SChannel): kurulan zincirde kullanıcının sertifikalarından biri olmalı.
3. **Host adı doğrulaması her zaman açık:** doğrudan bağlantı, SSH tüneli (gerçek DB host adına göre, ADR-0028),
   metadata bağlantısı, yeniden bağlanma ve iptal isteği aynı bağlayıcıyı kullanır. Hiçbir yerde `danger_accept_*`
   yok.
4. **CA şifrenin kime gideceğini belirler**, bu yüzden hedef değişikliği gibi ele alınır:
   - Korumalı (prod / read-only) bağlantıda CA'yı eklemek, değiştirmek ya da kaldırmak bağlantı adını yazmayı
     gerektirir (ADR-0011, `needs_confirmation_to_change_to`; frontend'de `protectedChanges`).
   - Kaydederken CA değiştiyse ve yeni şifre girilmediyse saklı şifre keychain'den silinir.
   - Test connection saklı şifreyi sadece host, port, kullanıcı, veritabanı **ve CA** aynıysa kullanır
     (db-safety-reviewer bulgusu: aksi halde kaydedilmemiş yanlış bir CA ile prod şifresi onaysız gönderilebilirdi).
5. **Dosya okuma:** sadece normal dosya, en fazla 2 MB. Tür kontrolü açılan dosya tanıtıcısında da yapılır ve
   okuma boyut sınırıyla yapılır, böylece arada değiştirilen bir yol kontrolü atlayamaz. DER (ikili) dosyalar
   reddedilir; hata mesajı `openssl x509 -inform der` ile dönüştürmeyi söyler. Hata mesajları dosya içeriği içermez.

## Değerlendirilen alternatifler

- **CA'yı sistem köklerine eklemek:** Daha az kırılır, ama bağlantı yine herhangi bir sistem CA'sının imzaladığı
  sertifikayı kabul eder; özel CA kullanmanın anlamı azalır.
- **`sslmode=require` (doğrulamasız TLS):** Pratik ama MITM'e açık. Hayır.
- **PEM'i uygulama dizinine kopyalamak ya da SHA-256 özetini saklamak:** Dosya seçildikten sonra içeriğinin
  değişmesine karşı korur. İlk sürümde yok (aşağıda kabul edilen risk).
- **Client sertifikası (mTLS):** Ayrı bir iş; özel anahtarın keychain'de saklanması gerekir. Takipte.

## Sonuçlar

- Olumlu: RDS / Cloud SQL / şirket CA'lı sunuculara doğrulamayı kapatmadan bağlanılır; seçilen CA dışındaki hiçbir
  CA'nın imzaladığı sertifika kabul edilmez.
- Olumsuz / kabul edilen riskler:
  - Onay **yolu** kapsar, dosyanın **içeriğini** değil. Dosyaya sonradan yazabilen biri güvenilen CA'ları onaysız
    değiştirebilir. Dosyayı kullanıcının yazabildiği ama başkalarının yazamadığı bir yerde tutmak gerekir.
  - Yol, açılmadan hemen önce bir FIFO ile değiştirilirse açılış bloklanabilir. Bunu yapabilen biri dosyanın
    içeriğini de değiştirebileceği için ayrıca ele alınmadı.
  - Bir ara CA ya da genel bir kök sabitlenirse altındaki her sertifikaya güvenilir ("bu CA'lara güven" bunu
    gerektirir). Linux'ta sadece ara CA içeren bir dosya, zincir köke ulaşmadığı için çalışmaz; Windows'ta çalışır.
  - Loopback hostlarda TLS kapalı olduğu için CA alanı yok sayılır.
  - Gerçek bir TLS sunucusuyla entegrasyon testi yok: test PostgreSQL'i SSL'siz, loopback'te TLS atlanıyor.
    Davranış birim testleri ve native-tls kodunun incelenmesiyle doğrulandı.
- Takip edilmesi gerekenler: client sertifikası (mTLS), PEM içeriğinin özetinin saklanması, SSL'li bir test
  sunucusuyla uçtan uca test.
