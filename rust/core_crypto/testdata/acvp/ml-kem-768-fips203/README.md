# Official ML-KEM-768 ACVP vectors

These fixtures are the ML-KEM-768 groups selected without changing test-case
contents from NIST's
[`usnistgov/ACVP-Server`](https://github.com/usnistgov/ACVP-Server/tree/975de31eb83d87039ec88934fdc47d8c312b892d)
repository at commit `975de31eb83d87039ec88934fdc47d8c312b892d`.

The source files identify `algorithm: ML-KEM`, `revision: FIPS203`, and
`vsId: 42`. The key-generation set is non-sample (`isSample: false`). The
encapsulation/decapsulation ACVP set is explicitly marked by NIST as sample
vectors (`isSample: true`); it is not described as a full ACVP validation
submission. Only ML-KEM-768 test groups 2 and 5 are retained from those source
files. All retained cases are run by the integration tests.

| Source file | Source SHA-256 | Retained cases |
|---|---|---:|
| [`ML-KEM-keyGen-FIPS203/prompt.json`](https://github.com/usnistgov/ACVP-Server/blob/975de31eb83d87039ec88934fdc47d8c312b892d/gen-val/json-files/ML-KEM-keyGen-FIPS203/prompt.json) | `3f9ce34f6c836c77958bad2729e837c3b213f44ac36c3065976e7acca6389523` | 25 ML-KEM-768 keyGen inputs |
| [`ML-KEM-keyGen-FIPS203/expectedResults.json`](https://github.com/usnistgov/ACVP-Server/blob/975de31eb83d87039ec88934fdc47d8c312b892d/gen-val/json-files/ML-KEM-keyGen-FIPS203/expectedResults.json) | `a253d0ad91c95ebea5b409673defef0aa49d65d4ed72286399e2e798ddf073a4` | 25 ML-KEM-768 keyGen expected outputs |
| [`ML-KEM-encapDecap-FIPS203/prompt.json`](https://github.com/usnistgov/ACVP-Server/blob/975de31eb83d87039ec88934fdc47d8c312b892d/gen-val/json-files/ML-KEM-encapDecap-FIPS203/prompt.json) | `998e22dfb12efb14ce9fdff911ca634b13612819a1806f25da69adba7e16db91` | 25 encapsulation + 10 decapsulation inputs |
| [`ML-KEM-encapDecap-FIPS203/expectedResults.json`](https://github.com/usnistgov/ACVP-Server/blob/975de31eb83d87039ec88934fdc47d8c312b892d/gen-val/json-files/ML-KEM-encapDecap-FIPS203/expectedResults.json) | `9089ec6ff2424da9f2782b89b2f831a329a3e28d6e5e24b802b78ff36ac61cdf` | 25 encapsulation + 10 decapsulation outputs |

The exact selected fixture files in this directory have these SHA-256 digests:

| Fixture | SHA-256 |
|---|---|
| `keygen_prompt.json` | `edf1190a26d4f9e43a3beab38033fe0c7e6f15d6f81440ce8ffd82e5ccbd844a` |
| `keygen_expected.json` | `91f8b2b4cb63e7cb6c5fe68d3889604a2058c8f69084e6361b74654a2ebd768e` |
| `encap_prompt.json` | `8cbd4711959cfcdc04cc00089dda1475832e4f760eb560d8f7684b467a5f4ef9` |
| `encap_expected.json` | `520d7a201eb2ef3dcddb49b81ec74845d3b8cb98935b877b6249633531e6ebd3` |

The independent test implementation is `ml-kem = 0.3.2`, an exact dev-only
dependency whose upstream crate documents FIPS 203 final support. The
non-sample key-generation group is an official ACVP AFT set: tests derive
keypairs from its supplied `d || z` and compare both `ek` and `dk` byte-for-byte
with NIST's expected outputs. The encapsulation group is an AFT sample set and
the decapsulation group is a VAL sample set; these are tested against their
published sample outputs, but are not described here as KATs or as a full
ACVP validation set. The pinned source does not label a separate ML-KEM-768
encapsulation/decapsulation KAT set. Key-generation outputs are also loaded
and checked by the production `aws-lc-rs` wrapper, and all decapsulation
sample cases run through both implementations.

The pinned NIST repository
[`README.md`](https://github.com/usnistgov/ACVP-Server/blob/975de31eb83d87039ec88934fdc47d8c312b892d/README.md#license)
contains the software license notice reproduced below; no separate license
file or fixture-specific licensing statement is present at the pinned
revision. These JSON fixtures are a selected ML-KEM-768 subset from that
repository; their selected test case contents are unchanged. The selection
and fixture packaging are the modifications made here (2026-10-09), and NIST
is acknowledged as the source. The reproduced notice is included to preserve
the upstream terms; this is not a legal determination of the data's status.

## NIST license notice

NIST-developed software is provided by NIST as a public service. You may use,
copy, and distribute copies of the software in any medium, provided that you
keep intact this entire notice. You may improve, modify, and create derivative
works of the software or any portion of the software, and you may copy and
distribute such modifications or works. Modified works should carry a notice
stating that you changed the software and should note the date and nature of
any such change. Please explicitly acknowledge the National Institute of
Standards and Technology as the source of the software.

NIST-developed software is expressly provided "AS IS." NIST MAKES NO WARRANTY
OF ANY KIND, EXPRESS, IMPLIED, IN FACT, OR ARISING BY OPERATION OF LAW,
INCLUDING, WITHOUT LIMITATION, THE IMPLIED WARRANTY OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, NON-INFRINGEMENT, AND DATA ACCURACY. NIST
NEITHER REPRESENTS NOR WARRANTS THAT THE OPERATION OF THE SOFTWARE WILL BE
UNINTERRUPTED OR ERROR-FREE, OR THAT ANY DEFECTS WILL BE CORRECTED. NIST DOES
NOT WARRANT OR MAKE ANY REPRESENTATIONS REGARDING THE USE OF THE SOFTWARE OR
THE RESULTS THEREOF, INCLUDING BUT NOT LIMITED TO THE CORRECTNESS, ACCURACY,
RELIABILITY, OR USEFULNESS OF THE SOFTWARE.

You are solely responsible for determining the appropriateness of using and
distributing the software and you assume all risks associated with its use,
including but not limited to the risks and costs of program errors,
compliance with applicable laws, damage to or loss of data, programs or
equipment, and the unavailability or interruption of operation. This software
is not intended to be used in any situation where a failure could cause risk
of injury or damage to property. The software developed by NIST employees is
not subject to copyright protection within the United States.

This vector testing establishes behavior against the cases listed above and
byte-format interoperability, not CMVP/FIPS 140 module validation, an
independent security audit, or production approval of the dev-only backend.
