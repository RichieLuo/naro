package main

import (
	"bytes"
	"io"
	"net/http"
	"testing"
)

func TestSmartTeamAssetsAreServedByProductionRelay(t *testing.T) {
	r, srv := liveRelayForTest(t)
	for _, asset := range []struct{ name, contentType string }{{"smart-teams.js", "text/javascript; charset=utf-8"}, {"smart-teams.css", "text/css; charset=utf-8"}} {
		t.Run(asset.name, func(t *testing.T) {
			response, err := http.Get(srv.URL + "/" + asset.name)
			if err != nil {
				t.Fatal(err)
			}
			defer response.Body.Close()
			if response.StatusCode != http.StatusOK {
				t.Fatalf("expected 200, got %d", response.StatusCode)
			}
			if got := response.Header.Get("Content-Type"); got != asset.contentType {
				t.Fatalf("content type = %q", got)
			}
			actual, err := io.ReadAll(response.Body)
			if err != nil {
				t.Fatal(err)
			}
			source, err := r.assets.Open(asset.name)
			if err != nil {
				t.Fatal(err)
			}
			defer source.Close()
			expected, err := io.ReadAll(source)
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(actual, expected) || len(actual) == 0 {
				t.Fatal("served asset differs from embedded source")
			}
			if response.Header.Get("Cache-Control") != "no-cache" {
				t.Fatal("asset must revalidate after deploy")
			}
		})
	}
}
