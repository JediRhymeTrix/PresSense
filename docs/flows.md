# PresSense control flow

[Architecture](architecture.md) · [Protocol](protocol.md) · [Developer handbook](developer.md)

## Sensor and desktop

```mermaid
flowchart LR
    R[LD2410C] -->|UART reports| B[ESP32 bridge]
    B -->|USB serial| H[C++ helper]
    H -->|bounded status pipe| D[Rust desktop]
    D -->|subscribe or pause| H
    D -->|validated settings or confirmed calibration| P[Local profile]
    P -->|launch settings| H
    H -->|optional verification| C[Camera worker]
    C -->|result| H
```

The helper owns the live port. A hidden dashboard stops requesting live telemetry. Pause keeps port ownership and suspends automation. Stop releases the port. Preview and verification have distinct ownership. A completed capture can survive reconnect while losing eligibility for the current learned fit.

## Actions and recovery

```mermaid
flowchart TD
    A[Fresh radar evidence] --> B[Presence and timing policy]
    B --> C{Coverage and route valid?}
    C -->|Yes| D[Platform action adapter]
    C -->|No| E[OS idle fallback for display power]
    D --> W[Windows]
    D --> M[macOS]
    D --> K[Plasma Wayland]
    X[Stale stream] --> Y[Invalidate evidence and recover]
    Y -->|fresh reports| A
    U[Manual saved target or shortcut] --> I[Monitor input adapter]
    I --> V[Windows DDC or macOS Shortcut]
```

Input switching is a separate explicit action. The display power policy never chooses an input. Display wake depends on an awake host and continued USB data. Local session access, permissions and topology still matter.

## Delivery

```mermaid
flowchart LR
    S[Reviewed source] --> F[S3 and C3 builds]
    F --> T[Verified setup resources]
    T --> H[Three desktop builds]
    G[Canonical guides] --> H
    G --> P[Private HTML preview]
    H --> E[Extract and smoke test]
    E --> A[Check five archive names and origins]
    A --> R[Read-only rehearsal]
    A -->|explicit publish dispatch| D[Private draft]
    D -->|verify asset digests| V[Prerelease]
```

A release dispatch runs the build again. The rehearsal and publish paths are separate. Neither establishes physical hardware coverage.
