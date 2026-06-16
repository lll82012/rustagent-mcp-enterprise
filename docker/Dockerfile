# ─── Build Stage ────────────────────────────────────────────────────────────────
FROM rust:1.80-slim-bookworm AS builder

# Install build dependencies
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Copy workspace manifests first for dependency caching
COPY Cargo.toml Cargo.lock* ./
COPY crates/common/Cargo.toml crates/common/
COPY crates/llm-client/Cargo.toml crates/llm-client/
COPY crates/mcp-protocol/Cargo.toml crates/mcp-protocol/
COPY crates/rag-service/Cargo.toml crates/rag-service/
COPY crates/agent-core/Cargo.toml crates/agent-core/
COPY crates/web-server/Cargo.toml crates/web-server/

# Create dummy source files for dependency resolution
RUN mkdir -p crates/common/src crates/llm-client/src crates/mcp-protocol/src \
    crates/rag-service/src crates/agent-core/src crates/web-server/src src && \
    for crate in common llm-client mcp-protocol rag-service agent-core web-server; do \
        echo "pub fn dummy() {}" > crates/$crate/src/lib.rs; \
    done && \
    echo "fn main() {}" > src/main.rs

# Build dependencies only (this layer is cached)
RUN cargo build --release && rm -rf src crates/*/src

# Copy actual source code
COPY crates/ crates/
COPY src/ src/

# Build the application
RUN cargo build --release

# ─── Runtime Stage ──────────────────────────────────────────────────────────────
FROM debian:bookworm-slim

# Install runtime dependencies
RUN apt-get update && apt-get install -y \
    ca-certificates \
    libssl3 \
    && rm -rf /var/lib/apt/lists/*

# Create non-root user
RUN useradd -m -u 1000 -s /bin/bash rustagent

WORKDIR /app

# Copy the binary from builder
COPY --from=builder /app/target/release/rustagent-mcp-enterprise /app/rustagent

# Copy configuration files
COPY config/ /app/config/

# Set ownership
RUN chown -R rustagent:rustagent /app

# Switch to non-root user
USER rustagent

# Expose the API port
EXPOSE 8080

# Health check
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -f http://localhost:8080/api/health || exit 1

# Run the application
ENV RUN_MODE=production
ENV CONFIG_DIR=/app/config

ENTRYPOINT ["/app/rustagent"]
