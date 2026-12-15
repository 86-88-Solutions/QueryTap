# syntax=docker/dockerfile:1
# The querytapd image. It packs prebuilt binaries: bin/querytapd-amd64 and bin/querytapd-arm64
# in the build context, from the release workflow or `cargo build --release -p querytap-server`.

FROM --platform=$BUILDPLATFORM busybox:1.37 AS dirs
RUN mkdir -p /out/var/lib/querytap

FROM gcr.io/distroless/cc-debian13:nonroot
ARG TARGETARCH
COPY --chmod=0755 bin/querytapd-${TARGETARCH} /usr/local/bin/querytapd
COPY docker.toml /etc/querytap/querytapd.toml
COPY --from=dirs --chown=65532:65532 /out/var/lib/querytap /var/lib/querytap
ENV QUERYTAP_CONFIG=/etc/querytap/querytapd.toml
VOLUME /var/lib/querytap
EXPOSE 7420
USER nonroot
ENTRYPOINT ["/usr/local/bin/querytapd"]
