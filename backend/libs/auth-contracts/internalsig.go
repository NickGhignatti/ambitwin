package authcontracts

import (
	"bytes"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"time"
)

const (
	SignatureHeader          = "X-Signature"
	SignatureTimestampHeader = "X-Signature-Timestamp"

	// maxSignedBodyBytes caps what RequireSignature reads before it can check the signature.
	maxSignedBodyBytes = 1 << 20
	// maxSignatureAge bounds replay of a captured call; both sides keep NTP time.
	maxSignatureAge = 60 * time.Second
	// a shorter HMAC key can be brute-forced from one captured call
	minSigningSecretBytes = 32
)

// SigningSecret turns the raw INTERNAL_SIGNING_SECRET into the key SignRequest and
// RequireSignature take. It refuses a key under 32 bytes, empty included, so a service
// with a guessable key fails at start instead of running unprotected.
func SigningSecret(raw string) ([]byte, error) {
	if len(raw) < minSigningSecretBytes {
		return nil, fmt.Errorf("INTERNAL_SIGNING_SECRET must be at least %d bytes, got %d", minSigningSecretBytes, len(raw))
	}
	return []byte(raw), nil
}

// SignRequest signs an internal service-to-service call. It sets SignatureTimestampHeader to
// the current Unix second and SignatureHeader to the lowercase hex HMAC-SHA256, made with
// secret, over "method\npath?query\ntimestamp\n" followed by body (nil for none). Binding
// method, path, query and time means a captured signature works for no other call, and
// for its own call only within maxSignatureAge.
func SignRequest(request *http.Request, secret, body []byte) {
	timestamp := strconv.FormatInt(time.Now().Unix(), 10)
	request.Header.Set(SignatureTimestampHeader, timestamp)
	request.Header.Set(SignatureHeader, sign(secret, request.Method, request.URL.RequestURI(), timestamp, body))
}

// VerifyRequest reports whether request carries a signature SignRequest made with secret
// over this method, path, query and body, no more than maxSignatureAge away from now.
func VerifyRequest(request *http.Request, secret, body []byte) bool {
	timestamp := request.Header.Get(SignatureTimestampHeader)
	expected := sign(secret, request.Method, request.URL.RequestURI(), timestamp, body)
	return isFresh(timestamp) && hmac.Equal([]byte(request.Header.Get(SignatureHeader)), []byte(expected))
}

func sign(secret []byte, method, target, timestamp string, body []byte) string {
	mac := hmac.New(sha256.New, secret)
	fmt.Fprintf(mac, "%s\n%s\n%s\n", method, target, timestamp)
	mac.Write(body)
	return hex.EncodeToString(mac.Sum(nil))
}

func isFresh(timestamp string) bool {
	unixSeconds, err := strconv.ParseInt(timestamp, 10, 64)
	return err == nil && time.Since(time.Unix(unixSeconds, 0)).Abs() <= maxSignatureAge
}

// RequireSignature gates routes that only another in-network service may call; see SignRequest.
// The body is read once, up to 1 MiB (413 past it), and put back, so handlers still see it.
func RequireSignature(secret []byte) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.Header.Get(SignatureHeader) == "" {
				http.Error(w, "missing signature", http.StatusForbidden)
				return
			}

			body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxSignedBodyBytes))
			var tooLarge *http.MaxBytesError
			if errors.As(err, &tooLarge) {
				http.Error(w, "body too large", http.StatusRequestEntityTooLarge)
				return
			}
			if err != nil {
				http.Error(w, "cannot read body", http.StatusBadRequest)
				return
			}
			r.Body = io.NopCloser(bytes.NewReader(body))

			if !VerifyRequest(r, secret, body) {
				http.Error(w, "invalid signature", http.StatusForbidden)
				return
			}
			next.ServeHTTP(w, r)
		})
	}
}
