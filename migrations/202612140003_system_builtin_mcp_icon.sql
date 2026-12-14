-- Align built-in Linguist Admin MCP server icon with the system model caller icon.
UPDATE catalog_mcp_servers
SET icon = 'system'
WHERE id = 'msv_00000000'
  AND icon IN ('', 'terminal', 'mcpso-color', 'mcp');
