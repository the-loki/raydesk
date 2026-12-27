#!/bin/sh
set -eu
mkdir -p "$RAYDESK_NVENC_INCLUDE"
cd "$RAYDESK_NVENC_INCLUDE"
for header in nvEncodeAPI.h dynlink_cuda.h dynlink_cuviddec.h dynlink_nvcuvid.h; do
    curl -fLsS --retry 5 -o "$header" "https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/n12.0.16.1/include/ffnvcodec/$header"
done
sha256sum -c - <<'EOF'
808db2a21232839ee8a6057601f1964e90b20385f6dbf080f3cd33f6470c66c4  nvEncodeAPI.h
2c74cf9b0ace0503ca18d2c43645d6cb1ec0dd7ea7163f7880bba5141586f275  dynlink_cuda.h
5feb9f02a09c003b59685cc2be88b43b9cc28e925c77d4070591d33995ab475d  dynlink_cuviddec.h
172834e058ceb76c741c600516b95a8b20786a20fe22855e97aa6b72540214bb  dynlink_nvcuvid.h
EOF
