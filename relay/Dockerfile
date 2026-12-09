# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM golang:1.23-alpine AS builder
ARG TARGETOS=linux
ARG TARGETARCH
RUN apk add --no-cache ca-certificates
WORKDIR /src/relay

COPY web/go.mod web/embed.go web/visualization-csp.txt /src/web/
COPY web/public /src/web/public
COPY relay/go.mod relay/go.sum ./
RUN go mod download
COPY relay/*.go relay/schema.sql ./

RUN CGO_ENABLED=0 GOOS=${TARGETOS} GOARCH=${TARGETARCH} \
    go build -trimpath -ldflags="-s -w" -o /out/naro-relay .

FROM scratch
LABEL org.opencontainers.image.title="Naro relay" \
      org.opencontainers.image.url="https://naro.chat" \
      org.opencontainers.image.licenses="MIT"

COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=builder /out/naro-relay /naro-relay

ENV NARO_RELAY_ADDR=0.0.0.0:7319
EXPOSE 7319
USER 65532:65532

ENTRYPOINT ["/naro-relay"]
