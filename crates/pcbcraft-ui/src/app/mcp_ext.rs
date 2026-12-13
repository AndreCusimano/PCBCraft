//! Dispatch to the per-area MCP tool files (`mcp_<area>.rs`), one per phase-2+ work area, so
//! areas can add tools without touching `mcp_tools.rs` / `mcp.rs`.

use super::*;
use serde_json::Value;

/// Every area's tool schemas.
pub(crate) fn ext_tools() -> Vec<Value> {
    let mut v = vec![];
    v.extend(mcp_netlist::tools());
    v.extend(mcp_erc::tools());
    v.extend(mcp_eco::tools());
    v.extend(mcp_conn::tools());
    v.extend(mcp_netexport::tools());
    v.extend(mcp_geom::tools());
    v.extend(mcp_rules::tools());
    v.extend(mcp_gerber::tools());
    v.extend(mcp_drill::tools());
    v.extend(mcp_plot::tools());
    v.extend(mcp_bom::tools());
    v.extend(mcp_meshload::tools());
    v.extend(mcp_meshbuild::tools());
    v.extend(mcp_libops::tools());
    v.extend(mcp_wizard::tools());
    v.extend(mcp_schobj::tools());
    v.extend(mcp_drc::tools());
    v.extend(mcp_route::tools());
    v.extend(mcp_tracks::tools());
    v.extend(mcp_pour::tools());
    v.extend(mcp_teardrop::tools());
    v.extend(mcp_view3d::tools());
    v.extend(mcp_step::tools());
    v.extend(mcp_job::tools());
    v.extend(mcp_libedit::tools());
    v.extend(mcp_highlight::tools());
    v.extend(mcp_length::tools());
    v.extend(mcp_autoroute::tools());
    v.extend(mcp_shove::tools());
    v.extend(mcp_gloss::tools());
    v.extend(mcp_pcbsel::tools());
    v.extend(mcp_textstyle::tools());
    v.extend(mcp_schsel::tools());
    v.extend(mcp_align::tools());
    v.extend(mcp_similar::tools());
    v.extend(mcp_annotate::tools());
    v.extend(mcp_placement::tools());
    v.extend(mcp_testpoint::tools());
    v.extend(mcp_package::tools());
    v.extend(mcp_array::tools());
    v.extend(mcp_wires::tools());
    v.extend(mcp_origin::tools());
    v.extend(mcp_classes::tools());
    v.extend(mcp_hier::tools());
    v.extend(mcp_hdi::tools());
    v.extend(mcp_viasout::tools());
    v.extend(mcp_planes::tools());
    v.extend(mcp_impedance::tools());
    v.extend(mcp_stackup::tools());
    v.extend(mcp_maskpaste::tools());
    v.extend(mcp_nettie::tools());
    v.extend(mcp_padstack::tools());
    v.extend(mcp_ercmatrix::tools());
    v.extend(mcp_backup::tools());
    v.extend(mcp_stackupdoc::tools());
    v.extend(mcp_rulesdoc::tools());
    v.extend(mcp_projlib::tools());
    v.extend(mcp_libstore::tools());
    v.extend(mcp_wks::tools());
    v.extend(mcp_general::tools());
    v.extend(mcp_outjob::tools());
    v.extend(mcp_docfiles::tools());
    v.extend(mcp_drawing::tools());
    v.extend(mcp_assembly::tools());
    v.extend(mcp_newproject::tools());
    v.extend(mcp_kicadsym::tools());
    v.extend(mcp_kicadfp::tools());
    v.extend(mcp_kicadlibs::tools());
    v.extend(mcp_kicadsch::tools());
    v.extend(mcp_kicadpcb::tools());
    v.extend(mcp_kicadproj::tools());
    v.extend(mcp_kicadimport::tools());
    v.extend(mcp_kicadexport::tools());
    v.extend(mcp_kicad3d::tools());
    v.extend(mcp_stepin::tools());
    v.extend(mcp_gerberx::tools());
    v.extend(mcp_odb::tools());
    v.extend(mcp_ipc2581::tools());
    v.extend(mcp_dxf::tools());
    v.extend(mcp_idf::tools());
    v.extend(mcp_panel::tools());
    v.extend(mcp_stepout::tools());
    v.extend(mcp_collide::tools());
    v.extend(mcp_ipc356::tools());
    v.extend(mcp_camview::tools());
    v.extend(mcp_shove2::tools());
    v.extend(mcp_routermode::tools());
    v.extend(mcp_dp2::tools());
    v.extend(mcp_bus::tools());
    v.extend(mcp_fanout::tools());
    v.extend(mcp_xsignal::tools());
    v.extend(mcp_arcroute::tools());
    v.extend(mcp_shield::tools());
    v.extend(mcp_place2::tools());
    v.extend(mcp_reuse::tools());
    v.extend(mcp_ar2::tools());
    v.extend(mcp_vclasses::tools());
    v.extend(mcp_vrules::tools());
    v.extend(mcp_vpob::tools());
    v.extend(mcp_vpoa::tools());
    v.extend(mcp_ustartpage::tools());
    v.extend(mcp_uproject::tools());
    v.extend(mcp_usheettpl::tools());
    v.extend(mcp_uguides::tools());
    v.extend(mcp_ulivesync::tools());
    v.extend(mcp_impwidth::tools());
    v.extend(mcp_drag::tools());
    v.extend(mcp_clearmatrix::tools());
    v.extend(mcp_params::tools());
    v.extend(mcp_libraries::tools());
    v.extend(mcp_parttypes::tools());
    mcp_libraries::add_library_arg(&mut v);
    v
}

impl WorkbenchApp {
    /// Runs one tool. A library tool with a `library` argument works on that library, not the active one.
    pub(super) fn call_ext(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let named = a.get("library").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        match named {
            Some(name) if mcp_libraries::LIBRARY_ARG_TOOLS.contains(&tool) => Some(self.call_in_library(name, tool, a)),
            _ => self.call_ext_chain(tool, a),
        }
    }

    /// Runs a library tool on library `name` by swapping it in as the active library for the call (the
    /// tool's own changes are saved by the library itself), then putting the active library back.
    fn call_in_library(&mut self, name: &str, tool: &str, a: &Value) -> Result<Value, String> {
        if !self.libs.names.iter().any(|n| n == name) {
            return Err(format!("No library called {name}"));
        }
        let lib = self.libs.open_lib(name);
        if let Some(e) = &lib.last_error {
            return Err(e.clone());
        }
        let saved = std::mem::replace(&mut self.lib, lib);
        let r = self.call_ext_chain(tool, a).unwrap_or_else(|| Err(format!("Unknown tool {tool}")));
        let _named = std::mem::replace(&mut self.lib, saved);
        // The named library is the active one: the call may have written it, so the active copy is read again
        // (otherwise a later save of the stale copy would undo the call).
        if self.libs.active == name {
            self.lib = self.libs.open_lib(name);
        }
        r
    }

    fn call_ext_chain(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        None.or_else(|| self.call_wks(tool, a))
            .or_else(|| self.call_netlist(tool, a))
            .or_else(|| self.call_erc(tool, a))
            .or_else(|| self.call_eco(tool, a))
            .or_else(|| self.call_conn(tool, a))
            .or_else(|| self.call_netexport(tool, a))
            .or_else(|| self.call_geom(tool, a))
            .or_else(|| self.call_rules(tool, a))
            .or_else(|| self.call_gerber(tool, a))
            .or_else(|| self.call_drill(tool, a))
            .or_else(|| self.call_plot(tool, a))
            .or_else(|| self.call_bom(tool, a))
            .or_else(|| self.call_meshload(tool, a))
            .or_else(|| self.call_meshbuild(tool, a))
            .or_else(|| self.call_libraries(tool, a))
            .or_else(|| self.call_parttypes(tool, a))
            .or_else(|| self.call_libops(tool, a))
            .or_else(|| self.call_wizard(tool, a))
            .or_else(|| self.call_schobj(tool, a))
            .or_else(|| self.call_drc(tool, a))
            .or_else(|| self.call_route(tool, a))
            .or_else(|| self.call_tracks(tool, a))
            .or_else(|| self.call_pour(tool, a))
            .or_else(|| self.call_teardrop(tool, a))
            .or_else(|| self.call_view3d(tool, a))
            .or_else(|| self.call_step(tool, a))
            .or_else(|| self.call_job(tool, a))
            .or_else(|| self.call_libedit(tool, a))
            .or_else(|| self.call_highlight(tool, a))
            .or_else(|| self.call_length(tool, a))
            .or_else(|| self.call_autoroute(tool, a))
            .or_else(|| self.call_shove(tool, a))
            .or_else(|| self.call_gloss(tool, a))
            .or_else(|| self.call_textstyle(tool, a))
            .or_else(|| self.call_pcbsel(tool, a))
            .or_else(|| self.call_schsel(tool, a))
            .or_else(|| self.call_align(tool, a))
            .or_else(|| self.call_similar(tool, a))
            .or_else(|| self.call_annotate(tool, a))
            .or_else(|| self.call_placement(tool, a))
            .or_else(|| self.call_testpoint(tool, a))
            .or_else(|| self.call_package(tool, a))
            .or_else(|| self.call_array(tool, a))
            .or_else(|| self.call_wires(tool, a))
            .or_else(|| self.call_origin(tool, a))
            .or_else(|| self.call_classes(tool, a))
            .or_else(|| self.call_hier(tool, a))
            .or_else(|| self.call_hdi(tool, a))
            .or_else(|| self.call_viasout(tool, a))
            .or_else(|| self.call_planes(tool, a))
            .or_else(|| self.call_impedance(tool, a))
            .or_else(|| self.call_stackup(tool, a))
            .or_else(|| self.call_maskpaste(tool, a))
            .or_else(|| self.call_nettie(tool, a))
            .or_else(|| self.call_padstack(tool, a))
            .or_else(|| self.call_ercmatrix(tool, a))
            .or_else(|| self.call_backup(tool, a))
            .or_else(|| self.call_stackupdoc(tool, a))
            .or_else(|| self.call_rulesdoc(tool, a))
            .or_else(|| self.call_projlib(tool, a))
            .or_else(|| self.call_libstore(tool, a))
            .or_else(|| self.call_general(tool, a))
            .or_else(|| self.call_outjob(tool, a))
            .or_else(|| self.call_docfiles(tool, a))
            .or_else(|| self.call_drawing(tool, a))
            .or_else(|| self.call_assembly(tool, a))
            .or_else(|| self.call_newproject(tool, a))
            .or_else(|| self.call_kicadsym(tool, a))
            .or_else(|| self.call_kicadfp(tool, a))
            .or_else(|| self.call_kicadlibs(tool, a))
            .or_else(|| self.call_kicadsch(tool, a))
            .or_else(|| self.call_kicadpcb(tool, a))
            .or_else(|| self.call_kicadproj(tool, a))
            .or_else(|| self.call_kicadimport(tool, a))
            .or_else(|| self.call_kicadexport(tool, a))
            .or_else(|| self.call_kicad3d(tool, a))
            .or_else(|| self.call_stepin(tool, a))
            .or_else(|| self.call_gerberx(tool, a))
            .or_else(|| self.call_odb(tool, a))
            .or_else(|| self.call_ipc2581(tool, a))
            .or_else(|| self.call_dxf(tool, a))
            .or_else(|| self.call_idf(tool, a))
            .or_else(|| self.call_panel(tool, a))
            .or_else(|| self.call_stepout(tool, a))
            .or_else(|| self.call_collide(tool, a))
            .or_else(|| self.call_ipc356(tool, a))
            .or_else(|| self.call_camview(tool, a))
            .or_else(|| self.call_shove2(tool, a))
            .or_else(|| self.call_routermode(tool, a))
            .or_else(|| self.call_dp2(tool, a))
            .or_else(|| self.call_bus(tool, a))
            .or_else(|| self.call_fanout(tool, a))
            .or_else(|| self.call_xsignal(tool, a))
            .or_else(|| self.call_arcroute(tool, a))
            .or_else(|| self.call_shield(tool, a))
            .or_else(|| self.call_place2(tool, a))
            .or_else(|| self.call_reuse(tool, a))
            .or_else(|| self.call_ar2(tool, a))
            .or_else(|| self.call_vclasses(tool, a))
            .or_else(|| self.call_vrules(tool, a))
            .or_else(|| self.call_vpob(tool, a))
            .or_else(|| self.call_vpoa(tool, a))
            .or_else(|| self.call_ustartpage(tool, a))
            .or_else(|| self.call_uproject(tool, a))
            .or_else(|| self.call_usheettpl(tool, a))
            .or_else(|| self.call_uguides(tool, a))
            .or_else(|| self.call_ulivesync(tool, a))
            .or_else(|| self.call_impwidth(tool, a))
            .or_else(|| self.call_drag(tool, a))
            .or_else(|| self.call_clearmatrix(tool, a))
            .or_else(|| self.call_params(tool, a))
    }
}
