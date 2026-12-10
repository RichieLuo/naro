package main

import (
	"bytes"
	"io"
	"io/fs"
	"net/http"
	"strings"
	"testing"
)

func TestWorkspaceAssetsAreServedByProductionRelay(t *testing.T) {
	r, srv := liveRelayForTest(t)
	type assetSpec struct{ name, contentType string }
	assets := []assetSpec{
		{"smart-teams.js", "text/javascript; charset=utf-8"},
		{"smart-teams.css", "text/css; charset=utf-8"},
		{"visualization-frame.html", "text/html; charset=utf-8"},
		{"icons/brand-dark.png", "image/png"},
		{"providers/claude.png", "image/png"},
		{"providers/openai.png", "image/png"},
		{"providers/antigravity.png", "image/png"},
		{"providers/grok.png", "image/png"},
		{"providers/deepseek.png", "image/png"},
		{"providers/muse.png", "image/png"},
	}
	modules, err := fs.Glob(r.assets, "app/*.js")
	if err != nil || len(modules) == 0 {
		t.Fatalf("workspace modules missing: %v", err)
	}
	for _, module := range modules {
		assets = append(assets, assetSpec{module, "text/javascript; charset=utf-8"})
	}
	for _, asset := range assets {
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
			if asset.name == "visualization-frame.html" {
				policy := response.Header.Get("Content-Security-Policy")
				if !strings.Contains(policy, "sandbox allow-scripts") || !strings.Contains(policy, "frame-ancestors 'self'") {
					t.Fatalf("visualization viewer must be sandboxed, got %q", policy)
				}
			}
		})
	}
}
