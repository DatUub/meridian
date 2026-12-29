# Contributing to Macabre Bench Tool

We welcome bug reports, hardware testing, documentation, code and independent reviews of our [benchmark methodology](docs/INTEGRITY.md).

## Before you start

Search existing issues and discussions. Small fixes and documentation improvements can go straight to a pull request. For a new benchmark, architectural change or change to result comparability, open a discussion or issue first. Describe the problem and how you would test the proposed solution.

## Benchmark integrity

We reject changes that inflate scores, hide dropped frames or rendering failures, apply undisclosed benchmark-specific optimizations, count generated frames as native, silently alter test conditions or scoring, or bypass integrity checks without documented technical justification and review.

For measurement changes, include evidence where practical. Record the build revision, hardware, driver, profile, route, settings and warm-up conditions. Compare like runs and explain any change to scoring or compatibility with saved results.

## Code and attribution

Submit only work you have the right to contribute under [GPL-3.0-only](LICENSE). Identify external code, assets and technical sources. Preserve license notices and update [credits](runner/CREDITS.md) and [source records](runner/SOURCES.md) where relevant. Keep proprietary game files, leaked code and restricted development materials out of submissions.

AI-assisted contributions are welcome. Review and test generated work before submitting it. You remain responsible for its correctness, security, originality and licensing.

## Pull requests

Follow the [build instructions](README.md#build-from-source). Keep unrelated changes separate. Explain what changed and why, list tests and results, and flag any gaps. Include screenshots for visual changes and describe any effect on benchmarks or older results.

## Project direction

Macabre Bench Tool is a modified version of [Meridian](https://github.com/ERROR890/meridian) and is maintained apart from it. We welcome collaboration, shared findings, common reporting formats and interoperability where practical. The maintainers of Macabre Bench Tool make final decisions about architecture, methodology, roadmap and releases.

Follow the [code of conduct](CODE_OF_CONDUCT.md) and use [private reporting](SECURITY.md) for vulnerabilities.
