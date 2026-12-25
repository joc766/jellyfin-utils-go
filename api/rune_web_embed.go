//go:build runeweb

package main

import (
	"embed"
	"io/fs"
)

//go:embed rune-web
var runeAssets embed.FS

func init() {
	var err error
	runeWeb, err = fs.Sub(runeAssets, "rune-web")
	if err != nil {
		panic(err)
	}
}
