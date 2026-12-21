// One invocation per independent block, with a shared slicing-by-four table.
override block_bytes: u32;
@group(0) @binding(0) var<storage, read> words: array<u32>;
@group(0) @binding(1) var<storage, read_write> results: array<u32>;
@group(0) @binding(2) var<uniform> length: u32;
var<workgroup> table: array<array<u32, 256>, 4>;

@compute @workgroup_size(64)
fn crc32(@builtin(global_invocation_id) id: vec3<u32>,
         @builtin(local_invocation_index) lane: u32) {
    for (var i = lane; i < 256u; i += 64u) {
        var state = i;
        for (var slice = 0u; slice < 4u; slice++) {
            for (var bit = 0u; bit < 8u; bit++) {
                state = (state >> 1u) ^ ((0u - (state & 1u)) & 0xedb88320u);
            }
            table[slice][i] = state;
        }
    }
    workgroupBarrier();

    var pos = id.x * block_bytes;
    if pos >= length { return; }
    let end = min(length, pos + block_bytes);
    var crc = 0xffffffffu;
    for (; pos + 4u <= end; pos += 4u) {
        let x = crc ^ words[pos >> 2u];
        crc = table[3][x & 255u] ^ table[2][(x >> 8u) & 255u]
            ^ table[1][(x >> 16u) & 255u] ^ table[0][x >> 24u];
    }
    for (; pos < end; pos++) {
        let byte = words[pos >> 2u] >> (8u * (pos & 3u));
        crc = (crc >> 8u) ^ table[0][(crc ^ byte) & 255u];
    }
    results[id.x] = ~crc;
}
