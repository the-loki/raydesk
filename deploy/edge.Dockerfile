FROM alpine:3.22
RUN apk add --no-cache caddy ca-certificates && \
    mkdir /data /config && chown -R 65532:65532 /data /config
ENV XDG_DATA_HOME=/data XDG_CONFIG_HOME=/config HOME=/tmp
COPY deploy/Caddyfile /etc/caddy/Caddyfile
USER 65532:65532
ENTRYPOINT ["caddy", "run", "--adapter", "caddyfile", "--config", "/etc/caddy/Caddyfile"]
