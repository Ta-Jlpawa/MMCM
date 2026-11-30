-- 初始化程序元数据；实例、方案与操作历史在对应功能中增加。
CREATE TABLE app_metadata (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

INSERT INTO app_metadata (key, value) VALUES ('product', 'MMCM');
