//! Every MCP tool called on a live (headless) `WorkbenchApp`, the way the MCP channel does it
//! (`mcp_pump` -> `mcp_call` on the UI thread). Only the window-free part of the app is used:
//! no textures, no MCP server, no prefs file, and the library is not persisted.
//!
//! A tool passes when it returns `Ok` or an `Err` with a message. A panic, an empty error or
//! "Unknown tool" (listed but not dispatched) fails the test.

use super::actions::Action;
use super::*;
use serde_json::Value;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

/// Tools that cannot run on a headless app, with the reason. Empty: every tool is called.
const SKIPS: &[(&str, &str)] = &[];

/// Plausible arguments per tool. `@DIR@` is replaced by a temp folder that `write_fixture_files` fills.
const FIXTURES: &[(&str, &str)] = &[
    ("get_workspace", r#"{}"#),
    ("list_libraries", r#"{}"#),
    ("list_part_types", r#"{}"#),
    (
        "save_part_type",
        r#"{"name":"Shunt","prefix":"RS","description":"Current sense shunt","params":[{"name":"Sense Voltage","unit":"mV"},{"name":"Power","unit":"W","required":true}]}"#,
    ),
    ("delete_part_type", r#"{"name":"Shunt"}"#),
    ("create_library", r#"{"name":"Team Lib"}"#),
    ("export_library", r#"{"name":"PCBCraft","path":"@DIR@/PCBCraft.zip"}"#),
    ("import_library", r#"{"path":"@DIR@/PCBCraft.zip","as_name":"Imported"}"#),
    ("expand_text", r#"{"document":"DemoBoard.SchDoc","text":"[Customer] [Title] [[x]"}"#),
    ("live_sync_status", r#"{}"#),
    ("set_project_version", r#"{"major":2,"minor":1}"#),
    ("set_project_parameter", r#"{"name":"tcaas","value":"trt"}"#),
    ("list_parameters", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("remove_project_parameter", r#"{"name":"tcaas"}"#),
    ("set_eco_generation", r#"{"change":"Add Components","enabled":false}"#),
    ("set_project_output_folder", r#"{"path":"@DIR@/Outputs"}"#),
    ("project_tree", r#"{}"#),
    ("recent_projects", r#"{}"#),
    ("remove_recent_project", r#"{"path":"@DIR@/missing.PrjPcb"}"#),
    (
        "set_pcb_text_style",
        r#"{"document":"DemoBoard.PcbDoc","target":"text:0","style":{"align":"Center","valign":"Top","bold":true,"font":"Mono"}}"#,
    ),
    ("set_class_clearance", r#"{"document":"DemoBoard.PcbDoc","a":"HV","b":"*","mm":0.5}"#),
    ("get_class_clearance_matrix", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("list_rules", r#"{"document":"DemoBoard.PcbDoc","category":"Routing","sort":"Name"}"#),
    (
        "new_rule",
        r#"{"document":"DemoBoard.PcbDoc","kind":"Clearance","name":"Clr_HS","scope":"net_class:HS","scope2":{"query":"InNet('GND') Or OnLayer('Top Layer')"}}"#,
    ),
    (
        "set_rule",
        r#"{"document":"DemoBoard.PcbDoc","name":"Width","fields":{"comment":"default width","values":{"min":0.15}}}"#,
    ),
    ("duplicate_rule", r#"{"document":"DemoBoard.PcbDoc","name":"Width","new_name":"Width_copy"}"#),
    ("set_rule_priority", r#"{"document":"DemoBoard.PcbDoc","name":"Width_copy","priority":1}"#),
    ("test_rule_query", r#"{"query":"InNetClass('HS') And Not OnLayer('Bottom Layer')"}"#),
    ("return_path_check", r#"{"document":"DemoBoard.PcbDoc","classes":["Default"],"max_gap_mm":0.5}"#),
    ("kicad_read_symbols", r#"{"path":"@DIR@/missing.kicad_sym"}"#),
    ("kicad_import_symbols", r#"{"path":"@DIR@/missing.kicad_sym","names":["R"]}"#),
    ("kicad_libraries", r#"{"kind":"symbols"}"#),
    ("import_kicad_worksheet", r#"{"path":"@DIR@/missing.kicad_wks"}"#),
    ("kicad_read_board", r#"{"path":"@DIR@/missing.kicad_pcb"}"#),
    ("set_snap_targets", r#"{"document":"DemoBoard.PcbDoc","pads":true,"grid":true,"guides":true}"#),
    (
        "add_guide",
        r##"{"document":"DemoBoard.PcbDoc","orientation":"h","at_mm":2.0,"color":"#ffcc00"}"##,
    ),
    ("list_guides", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("remove_guide", r#"{"document":"DemoBoard.PcbDoc","index":0}"#),
    ("set_guide", r#"{"document":"DemoBoard.PcbDoc","index":0,"visible":false,"at_mm":3.0}"#),
    ("step_info", r#"{"path":"@DIR@/missing.step"}"#),
    ("autoroute", r#"{"document":"DemoBoard.PcbDoc","passes":2,"time_s":5}"#),
    ("kicad_library_items", r#"{"library":"NoSuchKicadLib","kind":"symbols"}"#),
    ("kicad_search", r#"{"text":"R","kind":"symbols","limit":1}"#),
    ("create_sheet_template", r#"{"name":"Live template.SchTpl"}"#),
    ("get_sheet_template", r#"{"document":"Live template.SchTpl"}"#),
    (
        "set_sheet_template",
        r#"{"document":"Live template.SchTpl","template":{"paper":"A3","show_zones":true,"zones_h":4,"zones_v":4,"size":[300.0,100.0],"lines":[],"texts":[{"x":10.0,"y":10.0,"text":"=Title","size":8.0,"bold":true}],"params":[["DrawnBy",""]]}}"#,
    ),
    ("apply_sheet_template", r#"{"document":"Live template.SchTpl"}"#),
    (
        "kicad_place",
        r#"{"document":"DemoBoard.SchDoc","library":"NoSuchKicadLib","item":"R","x":100,"y":100}"#,
    ),
    (
        "kicad_read_footprint",
        concat!(r#"{"path":""#, env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/kicad_r0603.kicad_mod\"}"),
    ),
    (
        "kicad_import_footprints",
        concat!(r#"{"path":""#, env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/kicad_r0603.kicad_mod\"}"),
    ),
    ("open_document", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("create_project", r#"{"name":"Amplifier.PrjPcb"}"#),
    ("create_full_project", r#"{"name":"Full.PrjPcb","layers":4,"thickness":1.2,"hdi":"standard"}"#),
    ("complete_project", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("kicad_import_project", r#"{"path":"@DIR@/no-such-folder/Demo.kicad_pro"}"#),
    ("kicad_import_analyze", r#"{"path":"@DIR@/no-such-folder/Demo.kicad_pro"}"#),
    ("kicad_import_apply", r#"{"plan":{"pro":"@DIR@/no-such-folder/Demo.kicad_pro"}}"#),
    ("kicad_export_project", r#"{"project":"DemoBoard.PrjPcb","folder":"@DIR@/kicad"}"#),
    ("create_document", r#"{"project":"DemoBoard.PrjPcb","type":"schematic"}"#),
    ("get_schematic", r#"{"document":"DemoBoard.SchDoc"}"#),
    (
        "set_part_text_visibility",
        r#"{"document":"DemoBoard.SchDoc","designator":"R1","comment_visible":true,"params":{}}"#,
    ),
    ("set_part_type", r#"{"document":"DemoBoard.SchDoc","designator":"R1","type":"do_not_place"}"#),
    (
        "set_text_style",
        r##"{"document":"DemoBoard.SchDoc","target":"part:R1:designator","style":{"valign":"top","bold":true,"color":"#c00000"}}"##,
    ),
    ("kicad_read_schematic", r#"{"path":"@DIR@/missing.kicad_sch"}"#),
    (
        "place_part",
        r#"{"document":"DemoBoard.SchDoc","symbol":"Resistor","x":300,"y":200,"designator":"R9","value":"1k"}"#,
    ),
    ("add_wire", r#"{"document":"DemoBoard.SchDoc","points":[[100,100],[150,100],[150,150]]}"#),
    ("add_net_label", r#"{"document":"DemoBoard.SchDoc","x":100,"y":100,"text":"NETX"}"#),
    ("edit_part", r#"{"document":"DemoBoard.SchDoc","designator":"R1","value":"22k"}"#),
    ("delete_part", r#"{"document":"DemoBoard.SchDoc","designator":"R2"}"#),
    ("annotate_schematic", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("get_pcb", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "place_footprint",
        r#"{"document":"DemoBoard.PcbDoc","footprint":"RES-0603","x":20,"y":50,"designator":"R9","comment":"1k"}"#,
    ),
    (
        "move_footprint",
        r#"{"document":"DemoBoard.PcbDoc","designator":"R1","x":25,"y":30,"rotation":90}"#,
    ),
    (
        "add_track",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","width":0.25,"points":[[5,5],[20,5],[20,12]]}"#,
    ),
    (
        "place_arc",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","x":30,"y":40,"radius":3,"start_angle":0,"end_angle":90,"width":0.2}"#,
    ),
    (
        "place_fill",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","x1":50,"y1":50,"x2":55,"y2":55}"#,
    ),
    (
        "place_region",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","points":[[60,40],[70,40],[65,50]]}"#,
    ),
    ("add_via", r#"{"document":"DemoBoard.PcbDoc","x":10,"y":10,"diameter":0.8,"hole":0.4}"#),
    ("place_hole", r#"{"document":"DemoBoard.PcbDoc","x":10,"y":10,"diameter":3.2}"#),
    ("add_net", r#"{"document":"DemoBoard.PcbDoc","name":"NEWNET"}"#),
    ("rename_net", r#"{"document":"DemoBoard.PcbDoc","name":"OUT","new_name":"OUT2"}"#),
    ("remove_net", r#"{"document":"DemoBoard.PcbDoc","name":"NEWNET"}"#),
    ("set_net", r#"{"document":"DemoBoard.PcbDoc","net":"GND","track":0}"#),
    (
        "add_net_class",
        r#"{"document":"DemoBoard.PcbDoc","name":"Power","track_width":0.5,"clearance":0.2,"via_diameter":0.9,"via_hole":0.4}"#,
    ),
    ("set_board_size", r#"{"document":"DemoBoard.PcbDoc","width":80,"height":64}"#),
    (
        "set_board_outline",
        r#"{"document":"DemoBoard.PcbDoc","points":[[0,0],[80,0],[80,50],[40,64],[0,50]]}"#,
    ),
    ("reset_board_outline", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("set_stackup_copper_layers", r#"{"document":"DemoBoard.PcbDoc","count":4}"#),
    ("validate_project", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("update_pcb_from_schematic", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("get_messages", r#"{"limit":10}"#),
    ("list_library_components", r#"{"search":"res"}"#),
    (
        "save_library_component",
        r#"{"name":"Test Part","footprint":"RES-0603","symbol":"Resistor","value":"10k","description":"test","parameters":{"Tolerance":"1%"}}"#,
    ),
    ("delete_library_component", r#"{"name":"Test Part"}"#),
    ("save_workspace", r#"{"path":"@DIR@/workspace.dws"}"#),
    ("save_project_files", r#"{"folder":"@DIR@/project"}"#),
    ("project_files", r#"{}"#),
    ("open_project_files", r#"{"path":"@DIR@/workspace.dws"}"#),
    ("undo", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "place_line",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Mechanical 1","x1":1,"y1":1,"x2":10,"y2":1,"width":0.1}"#,
    ),
    (
        "place_keepout",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","points":[[30,30],[40,30],[40,40]]}"#,
    ),
    (
        "place_dimension",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Mechanical 1","x1":0,"y1":0,"x2":80,"y2":0,"offset":5}"#,
    ),
    (
        "place_room",
        r#"{"document":"DemoBoard.PcbDoc","name":"Room1","points":[[2,2],[30,2],[30,30],[2,30]]}"#,
    ),
    (
        "place_board_note",
        r#"{"document":"DemoBoard.PcbDoc","text":"Check this\nagain","x1":2,"y1":2,"x2":20,"y2":10}"#,
    ),
    (
        "place_board_shape",
        r#"{"document":"DemoBoard.PcbDoc","kind":"round_rectangle","layer":"Mechanical 1","x1":30,"y1":30,"x2":40,"y2":38,"radius":1,"filled":true}"#,
    ),
    ("get_netlist", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("run_erc", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("eco_diff", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("eco_apply", r#"{"project":"DemoBoard.PrjPcb","indices":[]}"#),
    ("update_schematics", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("get_connectivity", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("get_ratsnest", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("get_unrouted", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("get_shorts", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("export_netlist", r#"{"format":"csv","project":"DemoBoard.PrjPcb","path":"@DIR@/netlist.csv"}"#),
    ("layer_area", r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer"}"#),
    ("object_distance", r#"{"document":"DemoBoard.PcbDoc","a":{"track":0},"b":{"via":0}}"#),
    ("get_rules", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("create_rules_doc", r#"{"board":"DemoBoard.PcbDoc"}"#),
    ("link_board_rules", r#"{"board":"DemoBoard.PcbDoc","rules_doc":"Rules1.RulesDoc"}"#),
    ("get_rules_doc", r#"{"document":"Rules1.RulesDoc"}"#),
    (
        "set_rules",
        r#"{"document":"DemoBoard.PcbDoc","rules":[{"name":"Width1","kind":"Width","scope":"all","values":{"min":0.2,"preferred":0.25,"max":0.5}}]}"#,
    ),
    (
        "add_rule",
        r#"{"document":"DemoBoard.PcbDoc","rule":{"name":"Width2","kind":"Width","scope":"all","values":{"min":0.2,"preferred":0.25,"max":0.5}}}"#,
    ),
    ("remove_rule", r#"{"document":"DemoBoard.PcbDoc","name":"Width2"}"#),
    ("enable_rule", r#"{"document":"DemoBoard.PcbDoc","name":"Width2","enabled":false}"#),
    (
        "query_rule",
        r#"{"document":"DemoBoard.PcbDoc","kind":"Clearance","a":{"net":"GND"},"b":{"net":"VCC"}}"#,
    ),
    ("export_gerber", r#"{"document":"DemoBoard.PcbDoc","folder":"@DIR@/gerber"}"#),
    ("gerber_job", r#"{"document":"DemoBoard.PcbDoc","folder":"@DIR@/gerber"}"#),
    ("gerber_attributes", r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer"}"#),
    ("export_drill", r#"{"document":"DemoBoard.PcbDoc","folder":"@DIR@/drill"}"#),
    ("export_ipc2581", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/ipc2581/DemoBoard.xml"}"#),
    ("export_dxf", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.dxf"}"#),
    ("dxf_read", r#"{"path":"@DIR@/board.dxf"}"#),
    (
        "import_dxf_outline",
        r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.dxf","dxf_layer":"Board Outline"}"#,
    ),
    (
        "import_dxf_graphics",
        r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.dxf","dxf_layer":"Top Layer","layer":"Mechanical 1"}"#,
    ),
    ("gerber_read", r#"{"path":"@DIR@/gerber/DemoBoard-Profile.gbr"}"#),
    ("cam_compare", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("cam_render", r#"{"folder":"@DIR@/gerber","path":"@DIR@/cam_render.png"}"#),
    ("kicad_export_library", r#"{"folder":"@DIR@/kicad","which":"used-in-project"}"#),
    ("export_schematic_pdf", r#"{"project":"DemoBoard.PrjPcb","path":"@DIR@/schematic.pdf"}"#),
    (
        "export_board_pdf",
        r#"{"document":"DemoBoard.PcbDoc","layers":["Top Layer"],"path":"@DIR@/board.pdf"}"#,
    ),
    (
        "export_svg",
        r#"{"document":"DemoBoard.PcbDoc","layers":["Top Layer"],"path":"@DIR@/board.svg"}"#,
    ),
    ("get_bom", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("export_bom", r#"{"project":"DemoBoard.PrjPcb","path":"@DIR@/bom.csv"}"#),
    ("export_pnp", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/pnp.csv"}"#),
    ("export_odb", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/DemoBoard.tgz"}"#),
    ("add_variant", r#"{"project":"DemoBoard.PrjPcb","name":"Lite"}"#),
    (
        "set_variant_item",
        r#"{"project":"DemoBoard.PrjPcb","variant":"Lite","designator":"R1","fitted":false}"#,
    ),
    ("list_variants", r#"{"project":"DemoBoard.PrjPcb"}"#),
    (
        "set_variant_part_type",
        r#"{"project":"DemoBoard.PrjPcb","variant":"Lite","designator":"R1","type":"do_not_place"}"#,
    ),
    ("set_current_variant", r#"{"project":"DemoBoard.PrjPcb","variant":"[No Variations]"}"#),
    ("library_items", r#"{"kind":"rules"}"#),
    ("save_doc_to_library", r#"{"doc":"DemoBoard.SchDoc","name":"Live copy"}"#),
    ("doc_from_library", r#"{"project":"DemoBoard.PrjPcb","kind":"rules","name":"HDI"}"#),
    ("update_doc_from_library", r#"{"doc":"DemoBoard.SchDoc"}"#),
    ("library_stale_docs", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("remove_library_item", r#"{"kind":"rules","name":"Nope"}"#),
    ("general_list", r#"{"kind":"stackups"}"#),
    ("general_delete", r#"{"kind":"outputs","name":"Nope"}"#),
    ("general_rename", r#"{"kind":"rules","name":"Nope","new_name":"Other"}"#),
    ("save_snippet", r#"{"document":"DemoBoard.SchDoc","designators":["R1"],"name":"Live snippet"}"#),
    ("paste_snippet", r#"{"document":"DemoBoard.PcbDoc","name":"Live snippet","x":10,"y":10}"#),
    ("copy_channel_format", r#"{"document":"DemoBoard.PcbDoc","source":"_S1","targets":["_S2"]}"#),
    ("load_model_info", r#"{"path":"@DIR@/box.stl"}"#),
    ("step_mesh_report", r#"{"path":"@DIR@/empty.step"}"#),
    ("resolve_model_path", r#"{"path":"@DIR@/box.stl"}"#),
    ("model_report", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("collect_library_models", r#"{}"#),
    ("create_panel", r#"{"board":"DemoBoard.PcbDoc","cols":2,"rows":3}"#),
    ("panel_info", r#"{"document":"DemoBoard_Panel.PcbDoc"}"#),
    ("flatten_panel", r#"{"document":"DemoBoard_Panel.PcbDoc"}"#),
    ("get_assembly_info", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("export_stl", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.stl"}"#),
    ("make_library", r#"{"project":"DemoBoard.PrjPcb","replace":false}"#),
    ("make_project_library", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("get_project_library", r#"{"project":"DemoBoard.PrjPcb"}"#),
    (
        "copy_to_project_library",
        r#"{"project":"DemoBoard.PrjPcb","kind":"component","name":"RES_10K_0603"}"#,
    ),
    (
        "copy_to_general_library",
        r#"{"project":"DemoBoard.PrjPcb","kind":"component","name":"RES_10K_0603"}"#,
    ),
    (
        "remove_from_project_library",
        r#"{"project":"DemoBoard.PrjPcb","kind":"component","name":"RES_10K_0603"}"#,
    ),
    ("update_from_library", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("footprint_report", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "change_footprint",
        r#"{"document":"DemoBoard.PcbDoc","designator":"R1","footprint":"CAP-0603"}"#,
    ),
    ("footprint_presets", r#"{}"#),
    ("generate_footprint", r#"{"preset":"SOIC-8","name":"MY-SOIC-8"}"#),
    ("place_port", r#"{"document":"DemoBoard.SchDoc","name":"VIN","io":"input","x":100,"y":300}"#),
    ("place_off_sheet", r#"{"document":"DemoBoard.SchDoc","name":"OUT","x":600,"y":200}"#),
    ("place_junction", r#"{"document":"DemoBoard.SchDoc","x":200,"y":290}"#),
    ("place_no_erc", r#"{"document":"DemoBoard.SchDoc","x":400,"y":500}"#),
    ("place_bus", r#"{"document":"DemoBoard.SchDoc","points":[[100,500],[200,500]]}"#),
    ("place_bus_entry", r#"{"document":"DemoBoard.SchDoc","x1":200,"y1":490,"x2":210,"y2":500}"#),
    (
        "place_sheet_symbol",
        r#"{"document":"DemoBoard.SchDoc","designator":"U2","child":"Sensor_V2.SchDoc","x":600,"y":100,"w":100,"h":60,"entries":[{"name":"OUT","side":"right","offset":20,"io":"output"}]}"#,
    ),
    ("place_text", r#"{"document":"DemoBoard.SchDoc","text":"Hello","x":100,"y":50,"size":10}"#),
    ("place_note", r#"{"document":"DemoBoard.SchDoc","text":"note","x":100,"y":80,"w":50,"h":20}"#),
    (
        "place_drawing",
        r#"{"document":"DemoBoard.SchDoc","kind":"rect","x":100,"y":100,"w":50,"h":30}"#,
    ),
    ("get_sheet_objects", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("run_drc", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("clear_violations", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("drc_report", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/drc.html"}"#),
    (
        "route_connection",
        r#"{"document":"DemoBoard.PcbDoc","net":"GND","from":[16.54,44.92],"to":[24,40]}"#,
    ),
    ("round_corners", r#"{"document":"DemoBoard.PcbDoc","net":"GND","radius_mm":1.0}"#),
    ("straighten_corners", r#"{"document":"DemoBoard.PcbDoc","net":"GND"}"#),
    (
        "route_bus",
        r#"{"document":"DemoBoard.PcbDoc","connections":[["GND","U1.1","U1.2"],["GND","U1.3","U1.4"]],"pitch":0.5}"#,
    ),
    ("unroute", r#"{"document":"DemoBoard.PcbDoc","scope":"net","net":"GND"}"#),
    ("slice_tracks", r#"{"document":"DemoBoard.PcbDoc","x1":0,"y1":8,"x2":80,"y2":8}"#),
    ("drag_segment", r#"{"document":"DemoBoard.PcbDoc","track":0,"segment":0,"dx":0.5,"dy":0}"#),
    ("drag_via", r#"{"document":"DemoBoard.PcbDoc","via":0,"dx":0.5,"dy":0,"mode":"push"}"#),
    ("remove_loops", r#"{"document":"DemoBoard.PcbDoc","net":"GND"}"#),
    ("clean_tracks", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "place_pour",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Bottom Layer","net":"GND","points":[[1,1],[79,1],[79,63],[1,63]],"priority":1,"remove_islands":true,"min_area_mm2":0.1}"#,
    ),
    ("repour_all", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("get_pours", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("add_teardrops", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("remove_teardrops", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "fanout_component",
        r#"{"document":"DemoBoard.PcbDoc","designator":"R1","direction":"alternating","via_in_pad":false}"#,
    ),
    ("bga_escape", r#"{"document":"DemoBoard.PcbDoc","designator":"R1","span":"through"}"#),
    (
        "stitch_vias",
        r#"{"document":"DemoBoard.PcbDoc","net":"GND","pitch":5,"diameter":0.6,"hole":0.3,"points":[[5,60],[15,60],[15,62],[5,62]]}"#,
    ),
    ("add_via_fence", r#"{"document":"DemoBoard.PcbDoc","net":"OUT","shield":"GND","pitch":2}"#),
    (
        "add_guard_traces",
        r#"{"document":"DemoBoard.PcbDoc","net":"OUT","shield":"GND","pitch":2,"gap":0.3}"#,
    ),
    (
        "stitch_area",
        r#"{"document":"DemoBoard.PcbDoc","net":"GND","pitch":3,"pattern":"staggered","points":[[5,60],[15,60],[15,62],[5,62]]}"#,
    ),
    ("remove_shielding", r#"{"document":"DemoBoard.PcbDoc","shield":"GND","vias":[],"tracks":[]}"#),
    ("set_camera", r#"{"document":"DemoBoard.PcbDoc","yaw":30,"pitch":30,"distance":100}"#),
    ("fit_camera", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("pick_3d", r#"{"document":"DemoBoard.PcbDoc","x":0.5,"y":0.5}"#),
    ("export_step", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.step"}"#),
    ("export_idf", r#"{"document":"DemoBoard.PcbDoc","folder":"@DIR@/idf","units":"THOU"}"#),
    ("idf_read", r#"{"path":"@DIR@/idf/DemoBoard.emn"}"#),
    (
        "idf_apply",
        r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/idf/DemoBoard.emn","what":"both","dry_run":true}"#,
    ),
    ("get_output_job", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("set_output_job", r#"{"project":"DemoBoard.PrjPcb","job":{"name":"Job1","items":[]}}"#),
    ("run_outputs", r#"{"project":"DemoBoard.PrjPcb","folder":"@DIR@/outputs"}"#),
    ("create_outjob_doc", r#"{"project":"DemoBoard.PrjPcb","from":"legacy"}"#),
    ("get_outjob", r#"{"project":"DemoBoard.PrjPcb"}"#),
    (
        "set_outjob_item",
        r#"{"project":"DemoBoard.PrjPcb","op":"add","item":{"name":"Gerber","enabled":true,"kind":"Gerber","folder":"Gerber","variant":""}}"#,
    ),
    ("run_outjob", r#"{"project":"DemoBoard.PrjPcb","folder":"@DIR@/outjob"}"#),
    (
        "create_ic_symbol",
        r#"{"name":"TESTIC","pins":[{"number":"1","name":"A","type":"input"},{"number":"2","name":"B","type":"output"}],"save":false}"#,
    ),
    ("edit_symbol", r#"{"name":"Resistor","op":"fit_bbox"}"#),
    ("edit_footprint", r#"{"name":"RES-0603","op":"courtyard","margin":0.25}"#),
    ("validate_library_item", r#"{"kind":"footprint","name":"RES-0603"}"#),
    (
        "create_component",
        r#"{"name":"TestComp","footprints":["RES-0603"],"symbol":"Resistor","params":{"Tolerance":"1%"},"pin_map":{"1":"1","2":"2"}}"#,
    ),
    ("apply_part_type", r#"{"component":"TestComp","type":"Resistor"}"#),
    ("highlight_net", r#"{"document":"DemoBoard.PcbDoc","net":"GND"}"#),
    ("clear_highlight", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("cross_probe", r#"{"document":"DemoBoard.PcbDoc","designator":"R1"}"#),
    ("net_length", r#"{"document":"DemoBoard.PcbDoc","net":"GND"}"#),
    (
        "add_diff_pair",
        r#"{"document":"DemoBoard.PcbDoc","name":"DP1","positive":"VCC","negative":"OUT"}"#,
    ),
    ("diff_pair_report", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("add_length_group", r#"{"document":"DemoBoard.PcbDoc","name":"LG1","nets":["GND"],"target":10}"#),
    ("matched_length_report", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("equalize_net_lengths", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("create_xsignals", r#"{"document":"DemoBoard.PcbDoc","from":"U1","to":"U2"}"#),
    ("xsignal_lengths", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "tune_length",
        r#"{"document":"DemoBoard.PcbDoc","target":"net","name":"GND","target_mm":100,"style":"trombone","amplitude":1,"spacing":1}"#,
    ),
    ("export_dsn", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/board.dsn"}"#),
    ("import_ses", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/missing.ses"}"#),
    (
        "shove_track",
        r#"{"document":"DemoBoard.PcbDoc","net":"GND","from":{"x":10,"y":30,"layer":"Top Layer"},"to":[20,30],"mode":"push"}"#,
    ),
    ("set_route_mode", r#"{"document":"DemoBoard.PcbDoc","mode":"push"}"#),
    ("set_router_mode", r#"{"document":"DemoBoard.PcbDoc","mode":"hug"}"#),
    ("get_router_options", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "set_router_options",
        r#"{"document":"DemoBoard.PcbDoc","remove_loops":true,"corners":"90","width_source":"custom","width_mm":0.3,"via_from_rule":false,"via_dia_mm":0.6,"via_hole_mm":0.3}"#,
    ),
    ("route_diff_pair", r#"{"document":"DemoBoard.PcbDoc","pair":"DP1"}"#),
    ("diff_pair_check", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("gloss", r#"{"document":"DemoBoard.PcbDoc","nets":["GND"]}"#),
    ("retrace", r#"{"document":"DemoBoard.PcbDoc","nets":["GND"]}"#),
    ("select_objects", r#"{"document":"DemoBoard.PcbDoc","items":[{"track":0},{"footprint":"R1"}]}"#),
    ("select_in_rect", r#"{"document":"DemoBoard.PcbDoc","x1":0,"y1":0,"x2":80,"y2":64}"#),
    ("get_selection", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("move_selection", r#"{"document":"DemoBoard.PcbDoc","dx":1,"dy":1}"#),
    ("delete_selection", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("select_sheet_objects", r#"{"document":"DemoBoard.SchDoc","items":[{"kind":"part","index":0}]}"#),
    ("select_sheet_rect", r#"{"document":"DemoBoard.SchDoc","x1":100,"y1":100,"x2":700,"y2":700}"#),
    ("get_sheet_selection", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("move_sheet_selection", r#"{"document":"DemoBoard.SchDoc","dx":10,"dy":0}"#),
    ("delete_sheet_selection", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("align_footprints", r#"{"document":"DemoBoard.PcbDoc","designators":["R1","R2"],"op":"left"}"#),
    ("align_parts", r#"{"document":"DemoBoard.SchDoc","designators":["R1","C1"],"op":"left"}"#),
    ("align_to_grid", r#"{"document":"DemoBoard.PcbDoc","designators":["R1"],"grid":0.5}"#),
    (
        "find_similar",
        r#"{"document":"DemoBoard.PcbDoc","item":"pad R1.1","criteria":{"same_footprint":true}}"#,
    ),
    ("similar_footprints", r#"{"document":"DemoBoard.PcbDoc","designator":"R1"}"#),
    ("similar_parts", r#"{"document":"DemoBoard.SchDoc","designator":"R1","same_value":true}"#),
    ("query_objects", r#"{"document":"DemoBoard.PcbDoc","expr":"InNet('GND')"}"#),
    (
        "selection_memory",
        r#"{"document":"DemoBoard.PcbDoc","op":"store","items":["track 0.0"],"slot":1}"#,
    ),
    ("annotate", r#"{"project":"DemoBoard.PrjPcb","keep_existing":true,"update_board":false}"#),
    ("reset_duplicates", r#"{"project":"DemoBoard.PrjPcb"}"#),
    (
        "arrange_components",
        r#"{"document":"DemoBoard.PcbDoc","designators":["R1","R2"],"x1":0,"y1":0,"x2":40,"y2":20,"gap":1}"#,
    ),
    ("arrange_in_room", r#"{"document":"DemoBoard.PcbDoc","room":0}"#),
    ("swap_components", r#"{"document":"DemoBoard.PcbDoc","a":"R1","b":"R2"}"#),
    ("snap_components_to_grid", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("auto_place", r#"{"document":"DemoBoard.PcbDoc","iterations":2000,"seed":3}"#),
    ("optimize_pin_swaps", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("swap_gates", r#"{"document":"DemoBoard.PcbDoc","a":"U1:1","b":"U1:2"}"#),
    ("auto_testpoints", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("add_testpoint", r#"{"document":"DemoBoard.PcbDoc","designator":"R1","pad":"1"}"#),
    ("remove_testpoint", r#"{"document":"DemoBoard.PcbDoc","designator":"R1","pad":"1"}"#),
    ("testpoint_report", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/testpoints.csv"}"#),
    ("export_ipc356", r#"{"document":"DemoBoard.PcbDoc","path":"@DIR@/demo.ipc"}"#),
    (
        "package_project",
        r#"{"project":"DemoBoard.PrjPcb","path":"@DIR@/package.zip","include_outputs":false}"#,
    ),
    ("add_existing_documents", r#"{"project":"DemoBoard.PrjPcb","path":"@DIR@/missing.SchDoc"}"#),
    (
        "paste_array",
        r#"{"document":"DemoBoard.PcbDoc","designators":["R1"],"kind":{"linear":{"count":2,"dx":5,"dy":0}},"increment":10}"#,
    ),
    ("break_wire", r#"{"document":"DemoBoard.SchDoc","x":200,"y":290}"#),
    ("join_wires", r#"{"document":"DemoBoard.SchDoc"}"#),
    ("wire_net", r#"{"document":"DemoBoard.SchDoc","wire":0}"#),
    ("delete_wire_segment", r#"{"document":"DemoBoard.SchDoc","wire":0,"segment":0}"#),
    ("set_origin", r#"{"document":"DemoBoard.PcbDoc","x":5,"y":5}"#),
    ("reset_origin", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("jump", r#"{"document":"DemoBoard.PcbDoc","component":"R1","pad":"1"}"#),
    ("get_classes", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("list_object_classes", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("add_object_class", r#"{"document":"DemoBoard.PcbDoc","kind":"via","name":"Stitch"}"#),
    (
        "rename_object_class",
        r#"{"document":"DemoBoard.PcbDoc","kind":"via","name":"Stitch","new_name":"Stitching"}"#,
    ),
    ("add_via_to_class", r#"{"document":"DemoBoard.PcbDoc","via":0,"class":"Stitching"}"#),
    ("remove_via_from_class", r#"{"document":"DemoBoard.PcbDoc","via":0,"class":"Stitching"}"#),
    (
        "add_pad_to_class",
        r#"{"document":"DemoBoard.PcbDoc","component":"U1","pad":"1","class":"Shield"}"#,
    ),
    (
        "remove_pad_from_class",
        r#"{"document":"DemoBoard.PcbDoc","component":"U1","pad":"1","class":"Shield"}"#,
    ),
    ("add_layer_to_class", r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","class":"Signal"}"#),
    (
        "remove_layer_from_class",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","class":"Signal"}"#,
    ),
    ("add_net_to_extra_class", r#"{"document":"DemoBoard.PcbDoc","net":"OUT","class":"Default"}"#),
    (
        "remove_net_from_extra_class",
        r#"{"document":"DemoBoard.PcbDoc","net":"OUT","class":"Default"}"#,
    ),
    ("remove_object_class", r#"{"document":"DemoBoard.PcbDoc","kind":"via","name":"Stitching"}"#),
    (
        "object_class_members",
        r#"{"document":"DemoBoard.PcbDoc","kind":"component","class":"<All Components>"}"#,
    ),
    (
        "set_object_class_members",
        r#"{"document":"DemoBoard.PcbDoc","kind":"component","class":"Passives","members":["R1"]}"#,
    ),
    (
        "add_component_class",
        r#"{"document":"DemoBoard.PcbDoc","name":"Passives","members":["R1","C1"]}"#,
    ),
    ("remove_component_class", r#"{"document":"DemoBoard.PcbDoc","name":"Passives"}"#),
    (
        "rename_component_class",
        r#"{"document":"DemoBoard.PcbDoc","name":"Passives","new_name":"Passive"}"#,
    ),
    ("set_class_members", r#"{"document":"DemoBoard.PcbDoc","class":"Passives","members":["R1"]}"#),
    ("remove_from_class", r#"{"document":"DemoBoard.PcbDoc","class":"Passives","members":["R1"]}"#),
    ("add_net_to_class", r#"{"document":"DemoBoard.PcbDoc","class":"Power","net":"VCC"}"#),
    ("rename_net_class", r#"{"document":"DemoBoard.PcbDoc","name":"Power","new_name":"PowerX"}"#),
    ("remove_net_class", r#"{"document":"DemoBoard.PcbDoc","name":"Power"}"#),
    ("room_from_class", r#"{"document":"DemoBoard.PcbDoc","class":"Passives","margin":1}"#),
    // Planes and backups
    (
        "set_plane_layer",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Bottom","plane":true,"net":"GND"}"#,
    ),
    (
        "add_plane_split",
        r#"{"document":"DemoBoard.PcbDoc","layer":"Bottom","net":"VCC","points":[[5,5],[30,5],[30,30],[5,30]]}"#,
    ),
    ("remove_plane_split", r#"{"document":"DemoBoard.PcbDoc","index":0}"#),
    ("get_plane", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("list_backups", r#"{}"#),
    ("backup_now", r#"{}"#),
    ("restore_backup", r#"{"path":"/nonexistent/backup.json"}"#),
    // Assembly documents
    ("create_assembly", r#"{"project":"DemoBoard.PrjPcb","name":"Live.AsmDoc"}"#),
    (
        "add_assembly_item",
        r#"{"assembly":"Live.AsmDoc","model":"/nonexistent/case.step","offset_mm":[0,0,5]}"#,
    ),
    ("set_assembly_item", r#"{"assembly":"Live.AsmDoc","item":1,"rot_deg":[0,0,90]}"#),
    ("remove_assembly_item", r#"{"assembly":"Live.AsmDoc","item":1}"#),
    ("get_assembly", r#"{"assembly":"Live.AsmDoc"}"#),
    // 3D clearance and assembly collisions (read only)
    ("check_3d_clearance", r#"{"document":"DemoBoard.PcbDoc","min":0.2}"#),
    ("assembly_collisions", r#"{"assembly":"Live.AsmDoc","min":0.2}"#),
    // Hierarchy, HDI, outputs, impedance, stack-up, mask/paste, net-ties, pad stacks, ERC matrix
    ("get_hierarchy", r#"{}"#),
    ("get_drill_pairs", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "set_drill_pairs",
        r#"{"document":"DemoBoard.PcbDoc","pairs":[{"from":"Top Layer","to":"Bottom Layer"}]}"#,
    ),
    ("place_via", r#"{"document":"DemoBoard.PcbDoc","x":20,"y":20,"tented":true}"#),
    (
        "set_via_span",
        r#"{"document":"DemoBoard.PcbDoc","index":0,"from":"Top Layer","to":"Bottom Layer"}"#,
    ),
    ("export_drill_pairs", r#"{"document":"DemoBoard.PcbDoc","folder":"@DIR@/drillpairs"}"#),
    ("drill_table", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("impedance_calc", r#"{"document":"DemoBoard.PcbDoc","layer":"Top","width":0.3}"#),
    ("impedance_solve", r#"{"document":"DemoBoard.PcbDoc","layer":"Top","target_ohm":50}"#),
    ("impedance_profiles", r#"{"document":"DemoBoard.PcbDoc","action":"get"}"#),
    ("impedance_width", r#"{"document":"DemoBoard.PcbDoc","net":"GND","layer":"Top Layer"}"#),
    ("set_profile_applies_to", r#"{"document":"DemoBoard.PcbDoc","profile":"50R SE","names":["RF"]}"#),
    ("stackup_materials", r#"{}"#),
    ("stackup_presets", r#"{"copper_layers":4,"thickness":1.6}"#),
    ("apply_stackup_preset", r#"{"document":"DemoBoard.PcbDoc","layers":4,"thickness":1.6}"#),
    ("stackup_check", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("set_stack_row", r#"{"document":"DemoBoard.PcbDoc","row":3,"thickness":1.5}"#),
    ("create_stackup_doc", r#"{"from":"board","document":"DemoBoard.PcbDoc"}"#),
    ("link_board_stackup", r#"{"document":"DemoBoard.PcbDoc","stackup":"none"}"#),
    ("get_stackup_doc", r#"{"document":"DemoBoard.PcbDoc"}"#),
    (
        "solve_impedance_dimension",
        r#"{"document":"DemoBoard.Stackup","profile":"90R USB","layer":"Top Layer","solve":"gap"}"#,
    ),
    (
        "save_stackup_part_to_library",
        r#"{"document":"DemoBoard.Stackup","part":"stackup","name":"Fixture stack","description":"live test"}"#,
    ),
    (
        "load_stackup_part_from_library",
        r#"{"document":"DemoBoard.Stackup","part":"stackup","name":"Fixture stack"}"#,
    ),
    ("get_mask_paste", r#"{"document":"DemoBoard.PcbDoc","designator":"U1"}"#),
    (
        "set_pad_mask_paste",
        r#"{"document":"DemoBoard.PcbDoc","footprint":"DIP-8","pad":"1","mask_expansion":0.05}"#,
    ),
    ("set_net_tie", r#"{"document":"DemoBoard.PcbDoc","footprint":"DIP-8","groups":[["1","2"]]}"#),
    ("make_net_tie_footprint", r#"{"document":"DemoBoard.PcbDoc","name":"NetTie-2"}"#),
    ("get_net_ties", r#"{"document":"DemoBoard.PcbDoc"}"#),
    ("set_pad_stack", r#"{"document":"DemoBoard.PcbDoc","footprint":"DIP-8","pad":"1"}"#),
    (
        "set_pad_custom_shape",
        r#"{"document":"DemoBoard.PcbDoc","footprint":"DIP-8","pad":"1","points":[[0,0],[0.5,0],[0.5,0.5]]}"#,
    ),
    (
        "get_pad_shape",
        r#"{"document":"DemoBoard.PcbDoc","designator":"U1","pad":"1","layer":"Top Layer"}"#,
    ),
    ("get_erc_matrix", r#"{}"#),
    ("set_erc_matrix_cell", r#"{"a":"Output","b":"Output","level":"Error"}"#),
    ("set_erc_check_level", r#"{"check":"undriven_input","level":"Warning"}"#),
    ("reset_erc_matrix", r#"{}"#),
    ("get_project_options", r#"{}"#),
    ("set_project_options_general", r#"{"description":"Test project"}"#),
    ("set_erc_level", r#"{"check":"circular_dependency","level":"Warning"}"#),
    ("set_connection_matrix_cell", r#"{"row":"Input Port","col":"Output Pin","level":"Warning"}"#),
    ("create_drawing", r#"{"project":"DemoBoard.PrjPcb"}"#),
    ("add_drawing_view", r#"{"kind":"notes","text":"Test note"}"#),
    ("add_drawing_annotation", r#"{"kind":"text","x":10,"y":10,"text":"Rev A"}"#),
    ("move_drawing_annotation", r#"{"index":0,"dx":2,"dy":1}"#),
    ("delete_drawing_annotation", r#"{"index":0}"#),
    ("apply_drawing_template", r#"{"template":"Assembly A3"}"#),
    ("add_bom_balloons", r#"{}"#),
    ("export_drawing", r#"{"path":"@DIR@/drawing.pdf"}"#),
];

/// Tools that act on something an earlier call creates: those FIXTURES run first, on the same app.
const PREREQS: &[(&str, &[&str])] = &[
    ("import_library", &["export_library"]),
    ("solve_impedance_dimension", &["create_stackup_doc"]),
    ("save_stackup_part_to_library", &["create_stackup_doc"]),
    ("load_stackup_part_from_library", &["create_stackup_doc", "save_stackup_part_to_library"]),
    ("duplicate_rule", &["set_rule"]),
    ("set_rule_priority", &["duplicate_rule"]),
    ("remove_guide", &["add_guide"]),
    ("remove_project_parameter", &["set_project_parameter"]),
    ("set_guide", &["add_guide"]),
    ("panel_info", &["create_panel"]),
    ("get_sheet_template", &["create_sheet_template"]),
    ("set_sheet_template", &["create_sheet_template"]),
    ("apply_sheet_template", &["create_sheet_template"]),
    ("flatten_panel", &["create_panel"]),
    ("dxf_read", &["export_dxf"]),
    ("import_dxf_outline", &["export_dxf"]),
    ("import_dxf_graphics", &["export_dxf"]),
    ("remove_net", &["add_net"]),
    ("paste_snippet", &["save_snippet"]),
    ("idf_read", &["export_idf"]),
    ("idf_apply", &["export_idf"]),
    ("add_plane_split", &["set_plane_layer"]),
    ("remove_plane_split", &["set_plane_layer", "add_plane_split"]),
    ("delete_library_component", &["save_library_component"]),
    ("apply_part_type", &["create_component"]),
    ("remove_rule", &["add_rule"]),
    ("enable_rule", &["add_rule"]),
    ("set_variant_item", &["add_variant"]),
    ("set_variant_part_type", &["add_variant"]),
    ("set_current_variant", &["add_variant"]),
    ("arrange_in_room", &["place_room"]),
    ("route_diff_pair", &["add_diff_pair"]),
    ("diff_pair_check", &["add_diff_pair"]),
    ("remove_testpoint", &["add_testpoint"]),
    ("move_selection", &["select_in_rect"]),
    ("delete_selection", &["select_in_rect"]),
    ("move_sheet_selection", &["select_sheet_rect"]),
    ("delete_sheet_selection", &["select_sheet_rect"]),
    ("rename_object_class", &["add_object_class"]),
    ("remove_object_class", &["add_object_class"]),
    ("remove_via_from_class", &["add_via_to_class"]),
    ("remove_pad_from_class", &["add_pad_to_class"]),
    ("remove_layer_from_class", &["add_layer_to_class"]),
    ("remove_net_from_extra_class", &["add_net_to_extra_class"]),
    ("remove_component_class", &["add_component_class"]),
    ("rename_component_class", &["add_component_class"]),
    ("set_class_members", &["add_component_class"]),
    ("set_object_class_members", &["add_component_class"]),
    ("remove_from_class", &["add_component_class"]),
    ("room_from_class", &["add_component_class"]),
    ("add_net_to_class", &["add_net_class"]),
    ("rename_net_class", &["add_net_class"]),
    ("remove_net_class", &["add_net_class"]),
    ("add_drawing_view", &["create_drawing"]),
    ("add_drawing_annotation", &["create_drawing"]),
    ("export_drawing", &["create_drawing"]),
    ("move_drawing_annotation", &["create_drawing", "add_drawing_annotation"]),
    ("delete_drawing_annotation", &["create_drawing", "add_drawing_annotation"]),
    ("apply_drawing_template", &["create_drawing"]),
    ("add_bom_balloons", &["create_drawing"]),
];

/// A small ASCII STL for the tools that read a model file.
const BOX_STL: &str = "solid box\nfacet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex 0 1 0\n endloop\nendfacet\nendsolid box\n";

/// A temp folder for the files the tools write, with the input files the fixtures read.
fn fixture_dir() -> std::path::PathBuf {
    // One folder per test thread: the live tests run in parallel and each one clears its folder.
    let thread = format!("{:?}", std::thread::current().id())
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>();
    let dir = std::env::temp_dir().join(format!("pcbcraft-mcp-live-{}-{thread}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("box.stl"), BOX_STL).expect("write box.stl");
    std::fs::write(dir.join("empty.step"), "ISO-10303-21;\nEND-ISO-10303-21;\n").expect("write empty.step");
    dir
}

fn fill_args(raw: &str, dir: &Path) -> Value {
    // Forward slashes: a Windows path's backslashes would be read as JSON escapes (Windows accepts `/` too).
    let text = raw.replace("@DIR@", &dir.display().to_string().replace('\\', "/"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad fixture JSON {raw}: {e}"))
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-text panic".into())
}

/// Document JSON as the workspace saves it, to compare before and after an edit.
fn doc_json(app: &WorkbenchApp, id: u64) -> Value {
    serde_json::to_value(&find_doc(&app.ws, id).expect("document").kind).expect("serialize")
}

#[test]
fn tool_schemas_are_well_formed() {
    let tools = crate::mcp::tools();
    let mut names = std::collections::HashSet::new();
    let mut problems = vec![];
    for t in &tools {
        let name = t["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            problems.push(format!("bad name {name:?}"));
        }
        if !names.insert(name.clone()) {
            problems.push(format!("duplicate tool {name}"));
        }
        if t["description"].as_str().is_none_or(|d| d.trim().is_empty()) {
            problems.push(format!("{name}: no description"));
        }
        let schema = &t["inputSchema"];
        if schema["type"] != "object" {
            problems.push(format!("{name}: inputSchema.type is not object"));
        }
        let Some(props) = schema.get("properties").and_then(|p| p.as_object()) else {
            problems.push(format!("{name}: properties is not an object"));
            continue;
        };
        for (pk, pv) in props {
            let ok = pv.get("type").is_some_and(|x| x.is_string() || x.is_array()) || pv.get("anyOf").is_some() || pv.get("enum").is_some();
            if !ok {
                problems.push(format!("{name}.{pk}: no type"));
            }
        }
        match schema.get("required") {
            None => {}
            Some(req) => match req.as_array() {
                None => problems.push(format!("{name}: required is not an array")),
                Some(req) => {
                    for r in req {
                        match r.as_str() {
                            Some(r) if props.contains_key(r) => {}
                            Some(r) => problems.push(format!("{name}: required '{r}' is not a property")),
                            None => problems.push(format!("{name}: required entry is not a string")),
                        }
                    }
                }
            },
        }
    }
    assert!(problems.is_empty(), "schema problems:\n{}", problems.join("\n"));
    println!("SCHEMAS {} tools well formed", tools.len());
}

#[test]
fn fixtures_match_schemas() {
    let dir = fixture_dir();
    let tools = crate::mcp::tools();
    let mut problems = vec![];
    for (name, raw) in FIXTURES {
        let Some(t) = tools.iter().find(|t| t["name"] == *name) else {
            problems.push(format!("{name}: fixture for a tool that does not exist"));
            continue;
        };
        let args = fill_args(raw, &dir);
        let props = t["inputSchema"]["properties"].as_object().unwrap();
        for k in args.as_object().unwrap().keys() {
            if !props.contains_key(k) {
                problems.push(format!("{name}: argument '{k}' is not in the schema"));
            }
        }
        for r in t["inputSchema"].get("required").and_then(|r| r.as_array()).into_iter().flatten() {
            if !args.get(r.as_str().unwrap()).is_some() {
                problems.push(format!("{name}: required argument '{r}' missing from fixture"));
            }
        }
    }
    assert!(problems.is_empty(), "fixture problems:\n{}", problems.join("\n"));
}

/// Calls every tool once on a fresh headless app. Passes when each returns Ok or a clean Err.
#[test]
fn every_tool_is_called_on_a_live_app() {
    let dir = fixture_dir();
    let mut report = vec![];
    let mut failures = vec![];
    let mut missing_fixture = vec![];
    for t in crate::mcp::tools() {
        let name = t["name"].as_str().unwrap().to_string();
        if let Some((_, why)) = SKIPS.iter().find(|s| s.0 == name) {
            report.push(format!("SKIP {name}: {why}"));
            continue;
        }
        let Some((_, raw)) = FIXTURES.iter().find(|f| f.0 == name) else {
            missing_fixture.push(name);
            continue;
        };
        let args = fill_args(raw, &dir);
        let mut app = WorkbenchApp::new_headless_demo();
        for pre in PREREQS.iter().filter(|p| p.0 == name).flat_map(|p| p.1.iter()) {
            let (_, pre_raw) = FIXTURES.iter().find(|f| f.0 == *pre).expect("prerequisite fixture");
            let _ = app.mcp_call(pre, &fill_args(pre_raw, &dir));
        }
        match catch_unwind(AssertUnwindSafe(|| app.mcp_call(&name, &args))) {
            Err(p) => failures.push(format!("{name} {args}: PANIC {}", panic_text(&*p))),
            Ok(Ok(v)) => report.push(format!("OK   {name}: {}", v.to_string().chars().take(100).collect::<String>())),
            Ok(Err(e)) if e.trim().is_empty() => failures.push(format!("{name} {args}: empty error message")),
            Ok(Err(e)) if e.starts_with("Unknown tool") => failures.push(format!("{name}: listed but not dispatched: {e}")),
            Ok(Err(e)) => report.push(format!("ERR  {name}: {e}")),
        }
    }
    for line in &report {
        println!("{line}");
    }
    assert!(missing_fixture.is_empty(), "tools without a fixture: {missing_fixture:?}");
    assert!(failures.is_empty(), "{} tool failures:\n{}", failures.len(), failures.join("\n"));
}

/// Editing tools go through the undo history: after the tool, the Undo action restores the document.
#[test]
fn edits_from_tools_are_undoable() {
    let dir = fixture_dir();
    let cases: [(&str, &str, u64); 5] = [
        (
            "add_track",
            r#"{"document":"DemoBoard.PcbDoc","layer":"Top Layer","width":0.25,"points":[[5,5],[20,5],[20,12]]}"#,
            2,
        ),
        ("add_via", r#"{"document":"DemoBoard.PcbDoc","x":10,"y":10,"diameter":0.8,"hole":0.4}"#, 2),
        (
            "place_line",
            r#"{"document":"DemoBoard.PcbDoc","layer":"Mechanical 1","x1":1,"y1":1,"x2":10,"y2":1,"width":0.1}"#,
            2,
        ),
        ("add_net_label", r#"{"document":"DemoBoard.SchDoc","x":100,"y":100,"text":"NETX"}"#, 1),
        (
            "place_part",
            r#"{"document":"DemoBoard.SchDoc","symbol":"Resistor","x":300,"y":200,"designator":"R9","value":"1k"}"#,
            1,
        ),
    ];
    let ctx = egui::Context::default();
    let mut problems = vec![];
    for (name, raw, id) in cases {
        let args = fill_args(raw, &dir);
        let mut app = WorkbenchApp::new_headless_demo();
        app.open_doc(id);
        let before = doc_json(&app, id);
        if let Err(e) = app.mcp_call(name, &args) {
            problems.push(format!("{name}: edit failed: {e}"));
            continue;
        }
        let edited = doc_json(&app, id);
        if edited == before {
            problems.push(format!("{name}: document did not change"));
            continue;
        }
        app.run(Action::Undo, &ctx);
        if doc_json(&app, id) != before {
            problems.push(format!("{name}: Undo did not restore the document"));
        } else {
            println!("UNDO ok {name}");
        }
    }
    assert!(problems.is_empty(), "undo problems:\n{}", problems.join("\n"));
}
