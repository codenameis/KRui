# 3D City Assets Attribution

The external 3D city models loaded at runtime by `krui-showcase` Page 6 (`6. 3D Viewer`) are sourced from the open-source CC0-1.0 **Low Poly City Kit (`kayquer/kit-cidade-lowpoly`)**:

- **Upstream Repository**: https://github.com/kayquer/kit-cidade-lowpoly
- **License**: CC0 1.0 Universal (Public Domain Dedication) — see [`LICENSE-CC0.txt`](LICENSE-CC0.txt)
- **Loading Model**: Loaded exclusively from disk at runtime via `std::fs::read` (never embedded with `include_bytes!`).

## Files in This Directory

- `lowpoly_city.glb` — Multi-block 3D urban district assembled strictly from uncompressed CC0-1.0 glTF 2.0 tiles on their native 2.0-unit grid:
  - Roads: `ruas/asfalto_cruzamento.glb`, `ruas/asfalto_reta.glb`
  - Parks: `parques/ecoparque.glb`
  - Commercial: `comercial/hotel.glb`, `comercial/escritorio.glb`, `comercial/banco.glb`, `comercial/galeria_salas.glb`, `comercial/loja_esquina.glb`
  - Civic & Transit: `publicos/biblioteca.glb`, `publicos/centro_tecnologia.glb`, `publicos/bombeiros.glb`, `transporte/estacao_trem.glb`
  - Residential: `residencial/casa_alto_padrao.glb`, `residencial/casa_media.glb`
- `parque.glb` — Unmodified upstream CC0-1.0 park tile (`models/parques/parque.glb`)
- `hotel.glb` — Unmodified upstream CC0-1.0 hotel tower tile (`models/comercial/hotel.glb`)
