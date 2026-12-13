-- The shared "data object": the same shape lua-xlsx sheets and lua-parquet reads have.
--   data[row].header   data[row][col_n]   #data   data.headers  data.nrows  data.ncols
--   data:totable()  data:col(name|n)  data:row(i)  data:value(row, name|n)  data:rows()
-- Rows are tables keyed by header; nulls are absent (nil).
local Data = {}
Data.__index = Data

function Data:totable()
  local out = {}
  for i = 1, #self do
    local r, plain = self[i], {}
    for _, h in ipairs(self.headers) do plain[h] = rawget(r, h) end
    out[i] = plain
  end
  return out
end

function Data:col(which)
  local h = type(which) == "number" and self.headers[which] or which
  if h == nil then error("no such column: " .. tostring(which), 2) end
  local known = false
  for _, x in ipairs(self.headers) do if x == h then known = true break end end
  if not known then error("no column named '" .. tostring(h) .. "'", 2) end
  local out = {}
  for i = 1, #self do out[i] = rawget(self[i], h) end
  return out
end

function Data:row(i) return self[i] end

function Data:value(i, which)
  local r = self[i]
  if r == nil then return nil end
  return r[which]
end

function Data:rows()
  local i = 0
  return function() i = i + 1; return self[i] end
end

-- Attach the data-object behaviour to `rows` (an array of header-keyed tables), in place.
local function build(rows, headers)
  local rmt = {}
  rmt.__len = function() return #headers end
  rmt.__index = function(r, k)
    if type(k) == "number" then
      local h = headers[k]
      if h ~= nil then return rawget(r, h) end
    end
  end
  for i = 1, #rows do setmetatable(rows[i], rmt) end
  rows.headers = headers
  rows.nrows = #rows
  rows.ncols = #headers
  return setmetatable(rows, Data)
end

-- duckdb.data(records [, headers]): wrap plain records (copied, the input is untouched).
-- Header order: the argument, else records.headers, else the sorted union of keys.
local function from(records, headers)
  if type(records) ~= "table" then
    error("duckdb.data expects an array of records, got " .. type(records), 2)
  end
  headers = headers or records.headers
  if headers == nil then
    local seen, list = {}, {}
    for i = 1, #records do
      for k in pairs(records[i]) do
        if type(k) == "string" and not seen[k] then seen[k] = true; list[#list + 1] = k end
      end
    end
    table.sort(list)
    headers = list
  else
    local copy = {}
    for i, h in ipairs(headers) do copy[i] = h end
    headers = copy
  end
  local rows = {}
  for i = 1, #records do
    local src, r = records[i], {}
    for _, h in ipairs(headers) do r[h] = src[h] end
    rows[i] = r
  end
  return build(rows, headers)
end

return { build = build, from = from }
