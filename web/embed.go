package web

import (
	"embed"
	"io/fs"
	"strings"
)

//go:embed public
var assets embed.FS

//go:embed visualization-csp.txt
var visualizationCSP string

// VisualizationFramePolicy is only for the static, sandboxed viewer document.
func VisualizationFramePolicy() string {
	return strings.TrimSpace(visualizationCSP) + "; sandbox allow-scripts; frame-ancestors 'self'"
}

// Assets returns the browser workspace files, rooted at the public directory.
func Assets() (fs.FS, error) {
	return fs.Sub(assets, "public")
}
