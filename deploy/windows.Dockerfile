FROM rust:1-trixie@sha256:6b610a3d7898d4531aee71ec90b7ac072f128c323e5719af8ff8a97fd1fbe663
RUN apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install -y --no-install-recommends g++-mingw-w64-x86-64-posix nasm cmake clang && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-pc-windows-gnu
WORKDIR /src
RUN apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install --no-install-recommends -y wine64 unzip && rm -rf /var/lib/apt/lists/*
RUN curl --retry 5 -fsSL -o /tmp/sdk.zip https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp/10.0.28000.3231/microsoft.windows.sdk.cpp.10.0.28000.3231.nupkg && \
    echo 'bd4d044d4ebde9841fcb89572f803ecf617f13740c433a87a5c1bab6e275fece  /tmp/sdk.zip' | sha256sum -c - && \
    unzip -j /tmp/sdk.zip 'c/bin/10.0.28000.0/x64/fxc.exe' 'c/bin/10.0.28000.0/x64/d3dcompiler_47.dll' -d /opt/fxc && rm /tmp/sdk.zip
ENV RAYDESK_NVENC_INCLUDE=/opt/raydesk/nvcodec
COPY deploy/nvenc-header.sh /tmp/
RUN sh /tmp/nvenc-header.sh
