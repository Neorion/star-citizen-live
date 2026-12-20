# Star Citizen SDK notices

`LICENSE` and `NOTICE` are copied unchanged from CIG's Star Citizen SDK
(https://github.com/cig-oss/starcitizen-sdk) at commit
6142464dc436238ea2b69ba714de5605272742ea ("Publish Star Citizen SDK
sc-5.0.4"). The crate `gc-telemetry` uses that SDK's `sc-telemetry-client`
and `sc-telemetry-proto` crates through a pinned git dependency.

The licence says these two files go with every copy of the app that
includes the SDK. The app shows them under Settings > Game telemetry, and the
installer puts them next to `gc-app.exe` as `STARCITIZEN-SDK-LICENSE.txt` and
`STARCITIZEN-SDK-NOTICE.txt`. When the pin moves, copy both files again from
the new commit.
