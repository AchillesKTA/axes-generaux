wit_bindgen::generate!({ path: "wit", world: "command-dialog-plugin" });

use craft::plugin::commands;
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::dialog_provider::Guest as DialogGuest;
use exports::craft::plugin::entry::Guest as EntryGuest;
use serde_json::{Value, json};

struct Plugin;

impl EntryGuest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        match entry.as_str() {
            "generaux" => generaux(&params),
            _ => Err(invalid("entry", format!("entrée inconnue : {entry}"))),
        }
    }
}

impl DialogGuest for Plugin {
    fn update_fields(_entry: String, values: String) -> Result<String, PluginError> {
        let parsed: Value = serde_json::from_str(&values).unwrap_or(json!({}));
        let mut patch = serde_json::Map::new();
        for n in 1..=4 {
            for name in ["dec_h", "dec_v", "dec_d1", "dec_d2"] {
                let key = format!("{name}_{n}");
                let number = parsed.get(&key).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let hint = if number.abs() < 1e-9 {
                    "Automatique : l'axe passe par le milieu."
                } else {
                    "Manuel : tu places cet axe."
                };
                patch.insert(key, json!({"hint": hint}));
            }
        }
        Ok(Value::Object(patch).to_string())
    }
}

struct Segment {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

struct Outline {
    lines: Vec<(f64, f64, f64, f64)>,
    circles: Vec<(f64, f64, f64)>,
}

struct AxisRow {
    sens: String,
    dec_h: f64,
    dec_v: f64,
    dec_d1: f64,
    dec_d2: f64,
}

fn generaux(params: &str) -> Result<String, PluginError> {
    let parsed: Value = serde_json::from_str(params).map_err(|e| invalid("params", e))?;
    let face = parsed
        .get("face")
        .and_then(|v| v.as_array())
        .and_then(|faces| faces.first())
        .ok_or_else(|| invalid("face", "choisis une face plane"))?;
    let body = face
        .get("body")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid("face", "la face n'a pas de corps"))?;
    let point = face
        .get("point")
        .cloned()
        .ok_or_else(|| invalid("face", "la face n'a pas de point"))?;
    let index = face
        .get("index")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| invalid("face", "la face n'a pas d'index"))?;
    let largeur = number_field(&parsed, "largeur", 0.4)?;
    let profondeur = number_field(&parsed, "profondeur", 0.3)?;
    if !(0.15..=2.0).contains(&largeur) {
        return Err(invalid("largeur", "entre 0,15 et 2 mm"));
    }
    if !(0.05..=5.0).contains(&profondeur) {
        return Err(invalid("profondeur", "entre 0,05 et 5 mm"));
    }
    let rows = axis_rows(&parsed)?;
    ensure_plane(body, index)?;

    let sketch_name = fresh_sketch("Axes")?;
    let created = run(
        "sketch.create",
        json!({
            "name": sketch_name,
            "project_edges": true,
            "plane": {"face": point, "body": body, "index": index}
        }),
    )?;
    let sketch_id = created
        .get("id")
        .cloned()
        .or_else(|| created.get("sketch").cloned())
        .ok_or_else(|| invalid("esquisse", "l'esquisse n'a pas d'identifiant"))?;
    let sketch_name = created
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&sketch_name)
        .to_string();

    let outline = run("sketch.inspect", json!({"sketch": sketch_id}))?;
    let projected = curve_ids(&outline);
    let (minx, miny, maxx, maxy) = bounds_of(&outline)?;
    let geom = outline_of(&outline);
    let margin = largeur / 2.0 + 0.2;
    let mut segments = Vec::new();
    let mut axes = Vec::new();
    for row in &rows {
        let before = segments.len();
        segments.extend(row_segments(row, minx, miny, maxx, maxy, &geom, margin)?);
        let placement = if row_is_auto(row) {
            "automatique"
        } else {
            "manuel"
        };
        axes.push(json!({
            "sens": row.sens,
            "placement": placement,
            "traits": segments.len() - before
        }));
    }
    if segments.is_empty() {
        return Err(invalid("face", "la face est trop petite pour ce trait"));
    }

    let mut lines = Vec::new();
    for segment in &segments {
        let drawn = run(
            "sketch.line",
            json!({
                "sketch": sketch_id,
                "connect": false,
                "points": [[segment.x0, segment.y0], [segment.x1, segment.y1]]
            }),
        )?;
        let id = drawn
            .pointer("/created/curves")
            .and_then(|v| v.as_array())
            .and_then(|curves| curves.first())
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid("esquisse", "le trait n'a pas été créé"))?
            .to_string();
        lines.push(id);
    }
    if !projected.is_empty() {
        run(
            "sketch.delete",
            json!({"sketch": sketch_id, "entities": projected}),
        )?;
    }
    run("sketch.finish", json!({}))?;

    let mut grooves = Vec::new();
    for (groove_index, line) in lines.iter().enumerate() {
        let name = if groove_index == 0 {
            "Rainure d'axe".to_string()
        } else {
            format!("Rainure d'axe {}", groove_index + 1)
        };
        run(
            "solid.extrude",
            json!({
                "sketch": sketch_id,
                "curves": [line],
                "thin": true,
                "thickness": largeur,
                "side": "center",
                "distance": profondeur,
                "direction": "negative",
                "operation": "cut",
                "targets": [body],
                "name": name
            }),
        )?;
        grooves.push(name);
    }

    let placement = if axes.iter().all(|axis| axis["placement"] == "automatique") {
        "automatique"
    } else {
        "manuel"
    };
    Ok(json!({
        "esquisse": sketch_name,
        "axes": axes,
        "placement": placement,
        "traits": segments.len(),
        "largeur_mm": largeur,
        "profondeur_mm": profondeur,
        "rainures": grooves
    })
    .to_string())
}

fn axis_rows(parsed: &Value) -> Result<Vec<AxisRow>, PluginError> {
    if parsed.get("sens_1").is_none() {
        if let Some(sens) = parsed.get("sens").and_then(|v| v.as_str()) {
            return Ok(vec![AxisRow {
                sens: known_sens(sens)?.to_string(),
                dec_h: 0.0,
                dec_v: 0.0,
                dec_d1: 0.0,
                dec_d2: 0.0,
            }]);
        }
    }
    let mut rows = vec![read_row(parsed, 1)?];
    for n in 2..=4 {
        let added = parsed
            .get(format!("ajouter_{n}"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !added {
            break;
        }
        rows.push(read_row(parsed, n)?);
    }
    Ok(rows)
}

fn read_row(parsed: &Value, n: u32) -> Result<AxisRow, PluginError> {
    let default = match n {
        1 => "croix",
        2 => "diagonale",
        _ => "verticale",
    };
    let sens = parsed
        .get(format!("sens_{n}"))
        .and_then(|v| v.as_str())
        .unwrap_or(default);
    Ok(AxisRow {
        sens: known_sens(sens)?.to_string(),
        dec_h: offset_field(parsed, &format!("dec_h_{n}"))?,
        dec_v: offset_field(parsed, &format!("dec_v_{n}"))?,
        dec_d1: offset_field(parsed, &format!("dec_d1_{n}"))?,
        dec_d2: offset_field(parsed, &format!("dec_d2_{n}"))?,
    })
}

fn known_sens(sens: &str) -> Result<&str, PluginError> {
    match sens {
        "horizontale" | "verticale" | "croix" | "diagonale" => Ok(sens),
        _ => Err(invalid(
            "sens",
            "horizontale, verticale, croix ou diagonale",
        )),
    }
}

fn row_is_auto(row: &AxisRow) -> bool {
    let values = match row.sens.as_str() {
        "horizontale" => [row.dec_h, 0.0],
        "verticale" => [row.dec_v, 0.0],
        "croix" => [row.dec_h, row.dec_v],
        "diagonale" => [row.dec_d1, row.dec_d2],
        _ => [0.0, 0.0],
    };
    values.iter().all(|value| value.abs() < 1e-9)
}

fn row_segments(
    row: &AxisRow,
    minx: f64,
    miny: f64,
    maxx: f64,
    maxy: f64,
    geom: &Outline,
    margin: f64,
) -> Result<Vec<Segment>, PluginError> {
    let midx = (minx + maxx) / 2.0;
    let midy = (miny + maxy) / 2.0;
    let specs: Vec<(f64, f64, f64, f64)> = match row.sens.as_str() {
        "horizontale" => vec![(midx, midy + row.dec_h, 1.0, 0.0)],
        "verticale" => vec![(midx + row.dec_v, midy, 0.0, 1.0)],
        "croix" => vec![
            (midx, midy + row.dec_h, 1.0, 0.0),
            (midx + row.dec_v, midy, 0.0, 1.0),
        ],
        "diagonale" => {
            let (dx, dy) = norm(maxx - minx, maxy - miny);
            let (px, py) = (-dy, dx);
            let (ex, ey) = norm(maxx - minx, miny - maxy);
            let (qx, qy) = (-ey, ex);
            vec![
                (
                    midx + px * row.dec_d1,
                    midy + py * row.dec_d1,
                    dx,
                    dy,
                ),
                (
                    midx + qx * row.dec_d2,
                    midy + qy * row.dec_d2,
                    ex,
                    ey,
                ),
            ]
        }
        _ => return Err(invalid("sens", "horizontale, verticale, croix ou diagonale")),
    };
    let mut segments = Vec::new();
    for (ox, oy, dx, dy) in specs {
        let Some(chord) = clip_line(ox, oy, dx, dy, geom).or_else(|| {
            if row_is_auto(row) {
                bbox_span(ox, oy, dx, dy, minx, miny, maxx, maxy)
            } else {
                None
            }
        }) else {
            return Err(invalid(
                "decalage",
                "ce décalage sort l'axe de la face",
            ));
        };
        let Some(segment) = shorten(chord.0, chord.1, chord.2, chord.3, margin) else {
            return Err(invalid(
                "decalage",
                "ce décalage sort l'axe de la face",
            ));
        };
        segments.push(segment);
    }
    Ok(segments)
}

fn bbox_span(
    ox: f64,
    oy: f64,
    dx: f64,
    dy: f64,
    minx: f64,
    miny: f64,
    maxx: f64,
    maxy: f64,
) -> Option<(f64, f64, f64, f64)> {
    if dx.abs() > 0.5 && dy.abs() < 0.5 {
        Some((minx, oy, maxx, oy))
    } else if dy.abs() > 0.5 && dx.abs() < 0.5 {
        Some((ox, miny, ox, maxy))
    } else if dx * dy > 0.0 {
        Some((minx, miny, maxx, maxy))
    } else {
        Some((minx, maxy, maxx, miny))
    }
}

fn clip_line(ox: f64, oy: f64, dx: f64, dy: f64, geom: &Outline) -> Option<(f64, f64, f64, f64)> {
    let mut hits = Vec::new();
    for (x0, y0, x1, y1) in &geom.lines {
        if let Some(t) = intersect_segment(*x0, *y0, *x1, *y1, ox, oy, dx, dy) {
            hits.push(t);
        }
    }
    if hits.is_empty() {
        for (cx, cy, radius) in &geom.circles {
            hits.extend(circle_hits(ox, oy, dx, dy, *cx, *cy, *radius));
        }
    }
    let mut t_min = f64::MAX;
    let mut t_max = f64::MIN;
    for t in hits {
        t_min = t_min.min(t);
        t_max = t_max.max(t);
    }
    if t_max - t_min < 1e-4 {
        return None;
    }
    Some((
        ox + t_min * dx,
        oy + t_min * dy,
        ox + t_max * dx,
        oy + t_max * dy,
    ))
}

fn intersect_segment(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    ox: f64,
    oy: f64,
    dx: f64,
    dy: f64,
) -> Option<f64> {
    let sx = x1 - x0;
    let sy = y1 - y0;
    let cross = dx * sy - dy * sx;
    if cross.abs() < 1e-9 {
        return None;
    }
    let qx = x0 - ox;
    let qy = y0 - oy;
    let t = (qx * sy - qy * sx) / cross;
    let u = (qx * dy - qy * dx) / cross;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    Some(t)
}

fn circle_hits(ox: f64, oy: f64, dx: f64, dy: f64, cx: f64, cy: f64, radius: f64) -> Vec<f64> {
    let fx = ox - cx;
    let fy = oy - cy;
    let b = 2.0 * (fx * dx + fy * dy);
    let c = fx * fx + fy * fy - radius * radius;
    let disc = b * b - 4.0 * c;
    if disc < 0.0 {
        return Vec::new();
    }
    let root = disc.sqrt();
    vec![(-b - root) / 2.0, (-b + root) / 2.0]
}

fn norm(dx: f64, dy: f64) -> (f64, f64) {
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        (1.0, 0.0)
    } else {
        (dx / len, dy / len)
    }
}

fn shorten(x0: f64, y0: f64, x1: f64, y1: f64, margin: f64) -> Option<Segment> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= margin * 2.0 + 0.5 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    Some(Segment {
        x0: x0 + ux * margin,
        y0: y0 + uy * margin,
        x1: x1 - ux * margin,
        y1: y1 - uy * margin,
    })
}

fn ensure_plane(body: &str, index: u64) -> Result<(), PluginError> {
    let faces = run("model.faces", json!({"body": body}))?;
    let list = faces
        .get("faces")
        .and_then(|v| v.as_array())
        .ok_or_else(|| invalid("face", "ce corps n'a pas de face"))?;
    let face = list
        .iter()
        .find(|face| face.get("index").and_then(|v| v.as_u64()) == Some(index));
    let kind = face
        .and_then(|face| face.get("surface_type").and_then(|v| v.as_str()))
        .unwrap_or("");
    if kind != "plane" {
        return Err(invalid(
            "face",
            "choisis une face plane. Un cylindre ou un cône ne porte pas ces axes.",
        ));
    }
    Ok(())
}

fn bounds_of(sketch: &Value) -> Result<(f64, f64, f64, f64), PluginError> {
    let mut minx = f64::MAX;
    let mut miny = f64::MAX;
    let mut maxx = f64::MIN;
    let mut maxy = f64::MIN;
    let mut any = false;
    let Some(curves) = sketch.get("curves").and_then(|v| v.as_array()) else {
        return Err(invalid("face", "le contour de la face n'a pas été lu"));
    };
    for curve in curves {
        for key in ["start_at", "end_at", "center", "mid_at"] {
            if let Some((x, y)) = point_of(curve.get(key)) {
                minx = minx.min(x);
                miny = miny.min(y);
                maxx = maxx.max(x);
                maxy = maxy.max(y);
                any = true;
            }
        }
        if let (Some((x, y)), Some(radius)) = (
            point_of(curve.get("center")),
            curve.get("radius").and_then(|v| v.as_f64()),
        ) {
            minx = minx.min(x - radius);
            miny = miny.min(y - radius);
            maxx = maxx.max(x + radius);
            maxy = maxy.max(y + radius);
            any = true;
        }
    }
    if !any {
        return Err(invalid("face", "le contour de la face n'a pas été lu"));
    }
    Ok((minx, miny, maxx, maxy))
}

fn outline_of(sketch: &Value) -> Outline {
    let mut outline = Outline {
        lines: Vec::new(),
        circles: Vec::new(),
    };
    let Some(curves) = sketch.get("curves").and_then(|v| v.as_array()) else {
        return outline;
    };
    for curve in curves {
        let start = point_of(curve.get("start_at"));
        let end = point_of(curve.get("end_at"));
        let center = point_of(curve.get("center"));
        let radius = curve.get("radius").and_then(|v| v.as_f64());
        if let (Some((cx, cy)), Some(radius)) = (center, radius) {
            if radius > 1e-6 {
                outline.circles.push((cx, cy, radius));
            }
            continue;
        }
        if let (Some((x0, y0)), Some((x1, y1))) = (start, end) {
            let dx = x1 - x0;
            let dy = y1 - y0;
            if dx * dx + dy * dy > 1e-4 {
                outline.lines.push((x0, y0, x1, y1));
            }
        }
    }
    outline
}

fn point_of(value: Option<&Value>) -> Option<(f64, f64)> {
    let value = value?;
    let pair = value.as_array()?;
    Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
}

fn curve_ids(sketch: &Value) -> Vec<String> {
    sketch
        .get("curves")
        .and_then(|v| v.as_array())
        .map(|curves| {
            curves
                .iter()
                .filter_map(|curve| curve.get("id").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn fresh_sketch(base: &str) -> Result<String, PluginError> {
    let design = run(
        "document.inspect",
        json!({"timeline": false, "bodies": false, "measure": false}),
    )?;
    let names: Vec<String> = design
        .get("sketches")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("name").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !names.iter().any(|name| name == base) {
        return Ok(base.to_string());
    }
    for index in 2..50 {
        let candidate = format!("{base} {index}");
        if !names.iter().any(|name| name == &candidate) {
            return Ok(candidate);
        }
    }
    Err(invalid("esquisse", "trop d'esquisses Axes déjà présentes"))
}

fn number_field(parsed: &Value, key: &str, default: f64) -> Result<f64, PluginError> {
    match parsed.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_f64().ok_or_else(|| invalid(key, "nombre attendu")),
    }
}

fn offset_field(parsed: &Value, key: &str) -> Result<f64, PluginError> {
    let value = number_field(parsed, key, 0.0)?;
    if !(-500.0..=500.0).contains(&value) {
        return Err(invalid(key, "entre -500 et 500 mm"));
    }
    Ok(value)
}

fn run(command: &str, args: Value) -> Result<Value, PluginError> {
    match commands::run(command, &args.to_string()) {
        Ok(reply) => Ok(serde_json::from_str(&reply).unwrap_or(Value::String(reply))),
        Err(PluginError::CommandFailed(failure)) => Err(invalid(
            command,
            format!("{} : {}", failure.command, failure.reason),
        )),
        Err(PluginError::PermissionDenied(reason)) => Err(invalid(command, reason)),
        Err(other) => Err(other),
    }
}

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure {
        field: field.into(),
        reason: reason.to_string(),
    })
}

export!(Plugin);
