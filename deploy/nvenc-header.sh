#!/bin/sh
set -eu
mkdir -p "$RAYDESK_NVENC_INCLUDE"
cd "$RAYDESK_NVENC_INCLUDE"
curl -fLsS --retry 5 -o nvEncodeAPI.h https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/n12.0.16.1/include/ffnvcodec/nvEncodeAPI.h
echo '808db2a21232839ee8a6057601f1964e90b20385f6dbf080f3cd33f6470c66c4  nvEncodeAPI.h' | sha256sum -c -
