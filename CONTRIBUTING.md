# Contributing to nacre-niri

nacre-niri is Nacre's fork of [niri](https://github.com/niri-wm/niri). Like niri, it is GPL-3.0-or-later ([license](LICENSE)), and contributions are accepted under the same terms.

## Where things go

- Bugs and requests for the fork: this repository has no issue tracker. Open an [issue in Nacre](https://github.com/nacre-desktop/nacre/issues/new/choose) and pick nacre-niri as the compositor.
- Anything that also happens on stock niri belongs upstream. Follow niri's [contributing guide](https://github.com/niri-wm/niri/blob/main/CONTRIBUTING.md), including its LLM policy, for anything you send there.
- Vulnerabilities: privately, as described in [SECURITY.md](SECURITY.md).

## Changing the fork

[Differences from upstream niri](docs/nacre/differences-from-niri.md) maps every fork change, and the contracts are in [docs/nacre](docs/nacre/README.md). A pull request that changes a contract updates its document. Most additions have a config switch; with it off, niri's upstream behaviour must stay unchanged.

Build and test as upstream does; [`.github/workflows/ci.yml`](.github/workflows/ci.yml) is the complete check.
