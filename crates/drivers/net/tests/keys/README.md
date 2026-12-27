# 시험용 클라이언트 인증서와 키

`dadb-driver-net` 시험에만 쓴다. 어느 서버에도 등록되어 있지 않다. 암호가 있는 키의 암호는 `key-pass`다. 모두 OpenSSL 3.5로 만들었다.

- RSA 키 하나를 여러 형식으로 바꾼 것: `rsa.pem`(PKCS#8), `rsa-pkcs1.pem`, `rsa.der`
- 그 키에 암호를 건 것: `encrypted-aes.pem`(기본값), `encrypted-aes.der`, `encrypted-3des-sha1.pem`, `encrypted-scrypt.pem`
- 읽지 못하는 방식으로 암호를 건 것: `old-pem.pem`(`-traditional`), `pbes1.pem`(`PBE-MD5-DES`), `pkcs12-pbe.pem`(`PBE-SHA1-3DES`)
- 그 키의 인증서: `rsa.crt`, `rsa-crt.der`, `rsa-v1.crt`(확장이 없는 X.509 v1)
- 다른 키와 그 인증서: `ec-sec1.pem`(SEC1), `ec.crt`
