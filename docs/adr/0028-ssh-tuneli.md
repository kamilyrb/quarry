# ADR-0028: SSH tüneli (grup bastion'ı)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0007'den beri gruplarda miras alınan bir "SSH tunnel" (bastion) alanı vardı, ama hiçbir şey yapmıyordu; durum
çubuğu ise "SSH tunnel" yazıyordu, yani kullanıcı trafiğin bastion'dan geçtiğini sanabilirdi. Prod veritabanları
genelde sadece bir bastion üzerinden erişilebilir. Kamil'in kararları: **sistemin `ssh` komutu** (gömülü istemci değil)
ve tünel üzerinden de **TLS zorunlu**.

## Karar

1. **Hangi bastion:** Bağlantının grubundan yukarı doğru, ssh host'u tanımlı ilk grup (`WorkspaceStore::inherited_ssh`).
   Değer bir `~/.ssh/config` alias'ı, `host`, `user@host` ya da `user@host:port` olabilir. Bir komut satırına gittiği
   için sıkı doğrulanır: sadece harf, rakam ve `._-@:`; ne kullanıcı ne host `-` ile başlayabilir; en fazla bir `@`.
   Seçenek sonu için `--` kullanılır.
2. **Yerel port yok:** İlk sürüm `ssh -L 127.0.0.1:<port>:…` kullanıyordu. db-safety-reviewer'ın bulguları:
   - Port ssh dinlemeye başlamadan önce başka bir yerel süreç tarafından kapılabilir; bastion'daki localhost DB'de
     (TLS'siz) şifre o sürece giderdi.
   - Port açıkken makinedeki her süreç bastion'ın adresinden veritabanına bağlanabilir (pg_hba bastion'a güveniyorsa
     şifresiz).
   - Uygulama çökünce `ssh` prod'a açık bir yönlendirmeyle arkada kalabilir.

   Bu yüzden her PostgreSQL bağlantısı (oturum, metadata bağlantısı, yeniden bağlanma, iptal isteği) kendi
   `ssh -W <db host>:<port>` sürecini açar ve veritabanıyla o sürecin stdin / stdout'u üzerinden konuşur
   (`tokio_postgres::Config::connect_raw`, `CancelToken::cancel_query_raw`). Dinleyen port yoktur. Bağlantı
   kapanınca stdin kapanır ve ssh kendiliğinden çıkar (5 sn sonra hâlâ çalışıyorsa öldürülür); uygulama ölünce de
   pipe'lar kapanır. Bedeli: bağlantı başına bir SSH oturumu (oturum + metadata = 2; iptal kısa ömürlü bir tane daha).
3. **ssh seçenekleri** (kullanıcının config'inin üzerine yazılır):
   - `BatchMode=yes`: hiçbir şey etkileşimli sorulmaz; ssh-agent ya da şifresiz anahtar gerekir.
   - `StrictHostKeyChecking=yes`: bilinmeyen ya da değişmiş host anahtarı her zaman reddedilir. Hata mesajı, anahtarı
     bir kez terminalde kontrol edip kabul etmeyi söyler.
   - `-a -x`, `ForwardAgent=no`, `ForwardX11=no`: kullanıcının anahtarları bastion'a açılmaz.
   - `ClearAllForwardings=yes` (`-W` bunu zaten içerir): config'teki ek port yönlendirmeleri açılmaz.
   - `ControlMaster=no`, `ControlPath=none`, `PermitLocalCommand=no`, keepalive ve `ConnectTimeout=10`.
   - `ssh` mutlak yolundan çağrılır (`/usr/bin/ssh`; Windows'ta `System32\OpenSSH\ssh.exe`); bulunamazsa PATH.
4. **TLS:** Tünel sadece bastion'a kadar şifreler; bastion → veritabanı arası iç ağdır. TLS zorunlu kalır ve
   sertifika **gerçek DB host adına** göre doğrulanır (`connect_raw`'a verilen TLS bağlayıcısı DB host'u adıyla
   kurulur). DB host'u `localhost` / loopback ise (veritabanı bastion'ın kendisinde) TLS gerekmez: trafik SSH
   kanalının içinde kalır.
5. **Görünürlük:** `SessionInfo.tunnel` açık oturumun gerçekten hangi bastion'dan geçtiğini söyler; durum çubuğu
   "via SSH <bastion>" yalnızca o zaman yazar. Grupta bastion tanımlı ama oturum açık değilse "SSH <bastion> on next
   connect". ssh'ın hata mesajının son satırı (300 karakterle) kullanıcıya gösterilir.

## Değerlendirilen alternatifler

- **Gömülü SSH istemcisi (`russh`):** Dış süreç yok; ama `~/.ssh/config`, ProxyJump, agent ve known_hosts desteğini
  kendimiz yazmak ve doğru yapmak gerekir.
- **`ssh -L` ile yerel port:** Tek SSH oturumu, basit; ama yukarıdaki port kapma, yerel erişim ve yetim süreç sorunları.
- **ControlMaster ile tek SSH oturumu:** Daha az giriş; ama arka planda kalan bir master süreç ve bir soket dosyası
  (uygulama ölünce kalabilir). Şimdilik yok.
- **Tünelde TLS'i isteğe bağlı yapmak:** Pratik; ama prod verisi bastion → DB arasında düz metin gider. Hayır.

## Sonuçlar

- Olumlu: Prod veritabanlarına bastion üzerinden, terminaldeki ssh ayarlarıyla, host anahtarı doğrulanarak ve
  yerel port açmadan bağlanılır; Stop tünelden de çalışır.
- Olumsuz / kabul edilen riskler: Kullanıcının config'inde `ProxyJump` varsa ara atlama noktası ssh'ı bizim
  seçeneklerimiz olmadan başlatılır; onun host anahtarı politikası kullanıcının kendi ayarından gelir
  (`StrictHostKeyChecking no` orada geçerli olur). Şifreyle ya da 2FA ile giriş yapan bastion'lar desteklenmez
  (BatchMode). Bağlantı başına bir SSH oturumu. Tünel koparsa oturum yeniden bağlanana kadar hata verir.
- Takip edilmesi gerekenler: ProxyJump zincirinin `ssh -G` ile kontrolü, ControlMaster, bağlantı başına SSH ayarı.
