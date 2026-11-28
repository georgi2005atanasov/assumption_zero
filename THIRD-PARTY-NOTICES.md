# Third-party materials

This client implements the Binance Spot SBE market-data format. Format source:
[Binance official stream schema](https://github.com/binance/binance-spot-api-docs/blob/master/sbe/schemas/stream_1_0.xml).
The Rust decoding path is hand-written; this repository does not bundle the
C# repository's SBE generator JAR or XML schema. Attribution does not establish
rights to redistribute recorded market data. The authors must check applicable
Binance terms before publishing a recording.

The historical C# capture client targets Binance Spot Testnet. The official
[TestNet terms](https://www.binance.com/en/about-legal/terms-testnets) do not, in
the inspected text, establish an explicit redistribution grant for our recorded
feed. Free testing access and public redistribution are separate questions;
this notice does not assert that academic redistribution is prohibited.

Cargo.toml and Cargo.lock identify the Rust dependencies and resolved versions.
Those dependencies retain their respective upstream licences and notices. This
file is not a complete transitive dependency licence audit and does not replace
the notices needed for redistribution of a compiled binary.

Original AssumptionZero code is MIT-licensed by owner approval on 28 November
2026. See `LICENSE` and `LICENSING.md`; upstream terms remain separate.
