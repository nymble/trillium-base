// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Command goverify checks ksa-cose exports with github.com/veraison/go-cose.
// stdin: [{"id", "cose", "pub", "suite"}] (hex). stdout: [{"id", "result"}].
package main

import (
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	_ "crypto/sha256" // registers SHA-256 for ES256
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"

	"github.com/veraison/go-cose"
)

type item struct {
	ID    string `json:"id"`
	Cose  string `json:"cose"`
	Pub   string `json:"pub"`
	Suite int    `json:"suite"`
}

type result struct {
	ID     string `json:"id"`
	Result string `json:"result"`
}

func check(it item) string {
	raw, err := hex.DecodeString(it.Cose)
	if err != nil {
		return "input: " + err.Error()
	}
	pub, _ := hex.DecodeString(it.Pub)
	var msg cose.Sign1Message
	if err := msg.UnmarshalCBOR(raw); err != nil {
		return "reject: decode: " + err.Error()
	}
	alg, err := msg.Headers.Protected.Algorithm()
	if err != nil {
		return "unsupported: " + err.Error()
	}
	var v cose.Verifier
	switch it.Suite {
	case 1:
		v, err = cose.NewVerifier(alg, ed25519.PublicKey(pub))
	case 2:
		x, y := elliptic.UnmarshalCompressed(elliptic.P256(), pub)
		if x == nil {
			return "input: bad P-256 key"
		}
		v, err = cose.NewVerifier(alg, &ecdsa.PublicKey{Curve: elliptic.P256(), X: x, Y: y})
	default:
		return "unsupported: suite"
	}
	if err != nil {
		return "unsupported: " + err.Error()
	}
	if err := msg.Verify(nil, v); err != nil {
		return "reject: " + err.Error()
	}
	return "accept"
}

func main() {
	var items []item
	if err := json.NewDecoder(os.Stdin).Decode(&items); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
	out := make([]result, 0, len(items))
	for _, it := range items {
		out = append(out, result{it.ID, check(it)})
	}
	_ = json.NewEncoder(os.Stdout).Encode(out)
}
