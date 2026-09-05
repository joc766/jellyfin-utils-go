#!/usr/bin/env bash

file_path="/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/testdata.txt"

while IFS= read -r line || [ -n "$line" ]; do
    echo "$line"
done <"$file_path"
