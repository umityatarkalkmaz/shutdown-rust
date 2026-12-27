# shutdown-rust

Windows, Linux ve macOS için kapanma zamanlayıcısı. `shutdown` isimli Python
projesinin Rust'a taşınmış hâli — tek dosyalık bir binary, kurulum gerektirmiyor.

İki şekilde kuruluyor: bir **süre** (saat/dakika/saniye) ya da bir **saat**
(örneğin 03:30). Kapanmayı işletim sistemine planlatıyor, geri sayımı gösteriyor
ve iptal ediyor.

## Kurulum

[Releases](https://github.com/umityatarkalkmaz/shutdown-rust/releases)
sayfasından kendi platformunuzun arşivini indirip binary'yi çalıştırın. Başka
bir şey kurmanıza gerek yok.

Linux'ta ve macOS'ta kapanmayı planlamak yetki istiyor. Yetki yoksa uygulama
size bunu söylüyor ve uygulama içi bir sayaca geçmeyi öneriyor — o sayacın da
başarısız olabileceğini açıkça yazarak. Bu sayaç pencere kapanınca durur, ve
bilgisayar o saatte uykudaysa uyanınca geç kalmış kapanmayı yapmaz.

Windows'ta zaten planlanmış bir kapanma varsa (örneğin pencereyi kapatıp yeniden
açtıysanız) uygulama bunu söyler, **Cancel Shutdown** da o kapanmayı iptal eder.

## Python sürümünden farkları

Port, orijinalin on bir kusurunu düzeltiyor. Tam liste
[`docs/SPEC.md`](docs/SPEC.md) bölüm 13'te; en önemlileri:

- **İptal artık doğrulanıyor.** Python sürümü iptalin başarılı olup olmadığına
  hiç bakmıyor ve arayüzü koşulsuz "Ready to schedule" yapıyordu. Yani makine
  hâlâ kapanacakken kullanıcıya güvende olduğu söyleniyordu. Portta arayüz,
  ancak iptal gerçekten gerçekleştiyse kurulu durumdan çıkıyor.
- **Geri sayım, işletim sisteminin tuttuğu ana geri sayıyor.** Linux dakika,
  macOS günün dakikasını alıyor; Python bu farkı yutuyor ve istenen süreyi
  gösteriyordu. Sayaç sıfırlanıp hiçbir şey olmuyor ya da makine sayaç
  bitmeden kapanıyordu.
- **macOS'ta 24 saatlik hata giderildi.** Python hedef dakikayı aşağı
  yuvarlıyor; sonuç geçmişte kalırsa macOS bunu ertesi güne planlıyor. 30
  saniyelik bir sayaç yaklaşık 24 saate dönüşebiliyordu.
- **Hatalar ayırt ediliyor.** Python her başarısızlığı "muhtemelen sudo/yönetici
  yetkisi yok" diye gösteriyordu — aralık dışı bir girdi için bile.
- **Belirli saat hesabı gerçek yerel zamanla yapılıyor**, gece yarısından beri
  geçen saniyeyle değil. Yaz saati geçişi olan günlerde doğru sonuç veriyor.
- **Gerçekten cross-platform.** Python sürümü kendini öyle ilan ediyor ama
  güvenlik modeli Windows'ta bulunmayan bir sabite dayanıyor.

## Geliştirme

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

Testler önce yazıldı, kod sonra. Davranış, Python orijinali gerçek girdilerle
çalıştırılarak kaydedilen 96 fixture'a karşı doğrulandı — `shutdown` komutu
`PATH`'in başına konan sahte bir binary ile değiştirilerek, hiçbir makine
kapatılmadan.

`unsafe` kullanımı `Cargo.toml`'da yasaklı.

## Lisans

MIT
