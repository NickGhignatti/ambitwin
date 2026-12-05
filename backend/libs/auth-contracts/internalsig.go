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

// SigningSecret refuses a key under 32 bytes: a short HMAC key is guessed from one captured call.
func SigningSecret(raw string) ([]byte, error) {
	if len(raw) < minSigningSecretBytes {
		return nil, fmt.Errorf("INTERNAL_SIGNING_SECRET must be at least %d bytes, got %d", minSigningSecretBytes, len(raw))
	}
	return []byte(raw), nil
}

// SignRequest signs method, path?query, unix time and body, so a captured signature replays nowhere else and expires in 60 s.
func SignRequest(request *http.Request, secret, body []byte) {
	timestamp := strconv.FormatInt(time.Now().Unix(), 10)
	request.Header.Set(SignatureTimestampHeader, timestamp)
	request.Header.Set(SignatureHeader, sign(secret, request.Method, request.URL.RequestURI(), timestamp, body))
}

// VerifyRequest reports whether request carries a fresh SignRequest signature made with secret.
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

// RequireSignature gates internal routes; it reads at most 1 MiB and puts the body back.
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
