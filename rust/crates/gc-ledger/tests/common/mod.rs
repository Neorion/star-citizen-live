//! Placeholder ledger lines (handle `TestPilot`, ids `9000000000xx`,
//! made-up commodity GUID) and feeding helpers.
#![allow(dead_code)]

use gc_core::{LineObserver, ObservedBatch};
use gc_ledger::LedgerObserver;
use gc_model::{LogRole, ParsedLine};

pub const DEPOT: &str = "Pyro5d_Outpost_col_xs_dpt_otlw_001";
pub const GUID: &str = "00000000-0000-4000-8000-00000000c0de";

pub const LOC: &str = "<2026-09-06T08:03:29.500Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[Pyro5d_Outpost_col_xs_dpt_otlw_001] [Inventory]";
pub const BUY: &str = "<2026-09-06T08:03:31.495Z> [Notice] <CEntityComponentCommodityUIProvider::SendCommodityBuyRequest> Sending SShopCommodityBuyRequest - playerId[900000000001] shopId[900000000002] shopName[SCShop_Trdpst_Warehouse_OTLW_Int_B] kioskId[900000000003] price[2523136.000000] shopPricePerCentiSCU[98.559998] resourceGUID[00000000-0000-4000-8000-00000000c0de] autoLoading[0] quantity[25600.000000 cSCU] Cargo Box Data: boxSize[8.000000] | unitAmount[32] [Team_CoreGameplayFeatures][Shops][UI]";
pub const OK: &str = "<2026-09-06T08:03:32.100Z> [Notice] <CEntityComponentShopUIProvider::RmShopFlowResponse> Received ShopFlowResponse - playerId[900000000001] shopId[900000000002] shopName[SCShop_Trdpst_Warehouse_OTLW_Int_B] kioskId[900000000003] kioskState[BuyRequestProcessing] result[Success] type[Buying]";

/// `line` with its time of day replaced (`HH:MM:SS.mmm`).
pub fn at(line: &str, time: &str) -> String {
    line.replacen("08:03:31.495", time, 1)
}

pub fn sell() -> String {
    "<2026-09-06T08:04:10.000Z> [Notice] <CEntityComponentCommodityUIProvider::SendCommoditySellRequest> Sending SShopCommoditySellRequest - playerId[900000000001] shopId[900000000002] shopName[SCShop_Trdpst_Warehouse_OTLW_Int_B] kioskId[900000000003] amount[400000.000000] transactionMode[Sell] resourceGUID[00000000-0000-4000-8000-00000000c0de] quantity[3200.000000 cSCU] [Team_CoreGameplayFeatures][Shops][UI]".into()
}

pub fn kiosk_buy() -> String {
    "<2026-09-06T08:05:00.000Z> [Notice] <CEntityComponentShopUIProvider::SendShopBuyRequest> Sending ShopBuyRequest - playerId[900000000001] shopId[900000000004] shopName[SCShop_Placeholder] kioskId[900000000005] client_price[2500.000000] itemClassGUID[crlf_consumable_healing_01] itemName[placeholder] quantity[5] [Team_CoreGameplayFeatures][Shops][UI]".into()
}

pub fn refinery() -> String {
    "<2026-09-06T08:06:00.000Z> [Notice] <CEntityComponentMiningShopUIProvider::OnRefineryRequest> playerId[900000000001] shopId[900000000006] kioskId[900000000007] price[1200.000000] [Team_CoreGameplayFeatures][Shops][UI]".into()
}

pub fn name_hint() -> String {
    "<2026-09-06T08:03:30.000Z> [Notice] <LoadShopInventoryData> resourceGUID[00000000-0000-4000-8000-00000000c0de] commodityName[ResourceType.Placeholdium] [Shops]".into()
}

/// A bare parsed line (the ledger reads only `raw`).
pub fn parsed(raw: &str) -> ParsedLine {
    ParsedLine {
        line: None,
        kind: "log:raw".into(),
        channel: None,
        tag: None,
        timestamp: None,
        raw: raw.into(),
        rest: String::new(),
        verified: true,
        fields: Default::default(),
    }
}

pub fn batch(o: &mut LedgerObserver, source: &str, live: bool, replay: bool, lines: &[&str]) {
    let lines: Vec<ParsedLine> = lines.iter().map(|l| parsed(l)).collect();
    o.on_lines(&ObservedBatch {
        source,
        role: if live { LogRole::Live } else { LogRole::Backup },
        live,
        lines: &lines,
        replay,
        end_of_file: false,
    });
}

/// An archive batch that finishes its file.
pub fn archive_end(o: &mut LedgerObserver, source: &str, lines: &[&str]) {
    let lines: Vec<ParsedLine> = lines.iter().map(|l| parsed(l)).collect();
    o.on_lines(&ObservedBatch {
        source,
        role: LogRole::Backup,
        live: false,
        lines: &lines,
        replay: false,
        end_of_file: true,
    });
}

pub fn live(o: &mut LedgerObserver, lines: &[&str]) {
    batch(o, "/logs/Game.log", true, false, lines);
}
