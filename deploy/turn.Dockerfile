FROM alpine:3.22
RUN apk add --no-cache coturn
COPY deploy/turn.sh /turn.sh
USER 65532:65532
ENTRYPOINT ["sh", "/turn.sh"]
