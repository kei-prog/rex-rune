# Tailnet relay test certificates

Test-only TLS material for `src/connection/tailnet_relay_tests.rs`. Nothing outside the
test suite reads these files, and the key protects nothing.

- `ca.der`: a self-signed P-256 test CA, `CN=Rex Rune tailnet relay test CA`.
- `leaf.der`: a certificate for `studio.tail1234.ts.net` (SAN DNS only, `serverAuth`),
  signed by that CA, valid until 2126.
- `leaf.key.der`: the leaf's PKCS#8 private key.

Generated with OpenSSL:

```sh
openssl ecparam -name prime256v1 -genkey -noout -out ca.key
openssl req -x509 -new -key ca.key -sha256 -days 36500 \
  -subj "/CN=Rex Rune tailnet relay test CA" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" -out ca.pem
openssl ecparam -name prime256v1 -genkey -noout -out leaf.key
openssl req -new -key leaf.key -subj "/CN=studio.tail1234.ts.net" -out leaf.csr
printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:studio.tail1234.ts.net\n' > ext
openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
  -days 36500 -sha256 -extfile ext -out leaf.pem
openssl x509 -in ca.pem -outform der -out ca.der
openssl x509 -in leaf.pem -outform der -out leaf.der
openssl pkcs8 -topk8 -nocrypt -in leaf.key -outform der -out leaf.key.der
```
