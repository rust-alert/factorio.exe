//! 最小 `serpent.block`：供 dataloader 报错与调试使用（不入库正版脚本）。

/// 注入到 Lua 全局的 serpent 子集。
pub const SERPENT_LUA: &str = r#"
serpent = {}
local function is_array(t)
  local n = 0
  for k, _ in pairs(t) do
    if type(k) ~= "number" then return false end
    if k > n then n = k end
  end
  return n == 0 or n == #t
end
local function esc(s)
  return (string.gsub(tostring(s), '"', '\\"'))
end
function serpent.block(val, opts)
  opts = opts or {}
  local maxlevel = opts.maxlevel or 8
  local function dump(v, level)
    if level > maxlevel then return "..." end
    local tv = type(v)
    if tv == "nil" then return "nil" end
    if tv == "boolean" then return v and "true" or "false" end
    if tv == "number" then return tostring(v) end
    if tv == "string" then return '"' .. esc(v) .. '"' end
    if tv == "function" then return "<function>" end
    if tv ~= "table" then return "<" .. tv .. ">" end
    local parts = {}
    if is_array(v) then
      for i = 1, #v do
        parts[#parts + 1] = dump(v[i], level + 1)
      end
      return "{" .. table.concat(parts, ", ") .. "}"
    end
    for k, x in pairs(v) do
      local key
      if type(k) == "string" and string.match(k, "^[%a_][%w_]*$") then
        key = k
      else
        key = "[" .. dump(k, level + 1) .. "]"
      end
      parts[#parts + 1] = key .. " = " .. dump(x, level + 1)
    end
    return "{" .. table.concat(parts, ", ") .. "}"
  end
  return dump(val, 0)
end
function serpent.line(val, opts)
  return serpent.block(val, opts)
end
"#;
