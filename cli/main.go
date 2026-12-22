// Command cli submits a JSON request on stdin to the local media server.
package main

import (
	"flag"
	"io"
	"log"
	"net/http"
	"os"
)

func main() {
	preview := flag.Bool("preview", false, "show the command without enqueuing")
	flag.Parse()
	path := "/queue"
	if *preview {
		path = "/preview"
	}
	resp, err := http.Post("http://127.0.0.1:8080"+path, "application/json", os.Stdin)
	if err != nil {
		log.Fatal(err)
	}
	defer resp.Body.Close()
	if _, err = io.Copy(os.Stdout, resp.Body); err != nil {
		log.Fatal(err)
	}
	if resp.StatusCode >= 400 {
		log.Fatal(resp.Status)
	}
}
