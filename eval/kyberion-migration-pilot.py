#!/usr/bin/env python3
"""Exercise migration against real Kyberion commands and synthetic data."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("kyberion", type=Path, help="Kyberion checkout with dependencies installed")
parser.add_argument("bin_dir", type=Path, help="CPT directory containing built binaries")
args = parser.parse_args()
repo = args.kyberion.resolve(strict=True)
cptdir = args.bin_dir.resolve(strict=True)

with tempfile.TemporaryDirectory(prefix="kyberion-cpt-pilot-") as tmp:
    base=Path(tmp).resolve()
    root=base/'legacy'
    root.mkdir()
    (root/'package.json').write_text('{"name":"kyberion-cpt-pilot","private":true}')
    for name in ['schemas/tenant-profile.schema.json','schemas/governed-work-item.schema.json','schemas/workitem-label-taxonomy.schema.json','governance/agent-policies.yaml','governance/security-policy.json','governance/role-assumption-policy.json']:
        rel=Path('knowledge/product')/name
        (root/rel).parent.mkdir(parents=True,exist_ok=True)
        shutil.copyfile(repo/rel,root/rel)
    env={k:v for k,v in os.environ.items() if not k.startswith('CPT_') and not k.startswith('KYBERION_')}
    env.update(KYBERION_ROOT=str(root),KYBERION_WORK_COORDINATION_NAMESPACE='cpt-pilot',
        KYBERION_BASE_ROLE='ecosystem_architect',MISSION_ROLE='mission_controller',CPT_CONFIG_DIR=str(base/'cpt-config'),CPT_STATE_DIR=str(base/'cpt-state'))
    def run(*args, cwd=repo, expected_error=None):
        p=subprocess.run(args,cwd=cwd,env=env,capture_output=True,text=True,timeout=35)
        if expected_error is None:
            assert p.returncode == 0, (args, p.stderr, p.stdout)
        else:
            assert p.returncode != 0 and expected_error in p.stderr, (args, p.stderr, p.stdout)
        return p.stdout
    draft=run('pnpm','--silent','tenant','create','cpt-pilot','--display-name','Synthetic Migration Pilot')
    assert str(root) in draft, 'Kyberion did not resolve the isolated fixture root'
    run('pnpm','--silent','tenant','create','cpt-pilot','--display-name','Synthetic Migration Pilot','--assigned-role','advisor','--apply')
    row=json.loads(run('pnpm','--silent','work','create-item','--item-id','WK-CPT-PILOT','--title','Synthetic procurement summary','--description','Synthetic migration verification','--status','archived','--tenant-slug','cpt-pilot','--organization-id','pilot-org','--project-id','pilot-project'))
    assert row['status']=='archived' and row['context']['organization_id']=='pilot-org',row
    cp=root.parent/'target'
    a=cp/'pilot'
    a.mkdir(parents=True)
    (cp/'.cpt-root.toml').touch()
    (a/'.label.toml').write_text('compartment = "pilot"')
    control=cptdir/'cpt-control'
    cpt=cptdir/'cpt'
    run(control,'--settings',cpt,'init')
    run(control,'--settings',cpt,'project','pilot-project','cpt-pilot','pilot-org','pilot',cp)
    mapping=base/'mapping.json'
    mapping.write_text(json.dumps({
        'source_instance': 'cpt-pilot', 'kyberion_root': str(repo), 'pnpm': shutil.which('pnpm'),
        'source_data_root': str(root), 'source_namespace': 'cpt-pilot',
        'cpt':str(cptdir/'cpt'),'managed_root':str(cp),'compartment_folder':str(a),'compartment':'pilot',
        'scope':{'tenant_slug':'cpt-pilot','organization_id':'pilot-org','project_id':'pilot-project'},
        'control':{'executable':str(control),'project':'pilot-project','actor':'pilot'},
        'items':[{'item_id':row['item_id'],'artifact':'work/output.txt','acceptance':['Review source']}]
    }))
    cli=cptdir/'cpt-kyberion-migrate'
    env.update(KYBERION_ROOT=str(base / 'wrong-root'),
               KYBERION_WORK_COORDINATION_NAMESPACE='wrong-namespace')
    preview = json.loads(run(cli, 'preview', mapping))
    assert preview['source_data_root'] == str(root)
    assert preview['source_namespace'] == 'cpt-pilot'
    assert not preview['items'][0]['blocked_by'],preview
    env.update(KYBERION_ROOT=str(root), KYBERION_WORK_COORDINATION_NAMESPACE='cpt-pilot')
    updated = json.loads(run(
        'pnpm', '--silent', 'work', 'update-status', '--item-id', row['item_id'],
        '--description', 'Updated after the first preview',
    ))
    assert updated['description'] != row['description'], updated
    run(cli, 'apply', mapping, preview['plan_sha256'],
        expected_error='migration plan changed; review a new preview')
    assert json.loads(run(control, '--settings', cpt, 'project-works', 'pilot-project'))['items'] == []
    assert json.loads(run(cptdir / 'cpt', 'work', 'inventory', cwd=a))['items'] == []

    refreshed = json.loads(run(cli, 'preview', mapping))
    assert refreshed['plan_sha256'] != preview['plan_sha256']
    first = json.loads(run(cli, 'apply', mapping, refreshed['plan_sha256']))
    again = json.loads(run(cli, 'apply', mapping, refreshed['plan_sha256']))
    assert first['imported']==again['imported']
    assert len(json.loads(run(control,'--settings',cpt,'project-works','pilot-project'))['items'])==1
    # Re-approval of a changed mapping cannot overwrite an existing Work opening.
    revised_mapping = json.loads(mapping.read_text())
    revised_mapping['items'][0].update(
        artifact='work/revised-output.txt', acceptance=['Review changed criteria'],
    )
    mapping.write_text(json.dumps(revised_mapping))
    revised = json.loads(run(cli, 'preview', mapping))
    assert revised['plan_sha256'] != refreshed['plan_sha256']
    run(cli, 'apply', mapping, revised['plan_sha256'],
        expected_error='failed while reading or registering scoped data')
    inventory = json.loads(run(cptdir / 'cpt', 'work', 'inventory', cwd=a))['items']
    assert [item['work'] for item in inventory] == [first['imported'][0]['work']]
    assert inventory[0]['opened_sha256'] == first['imported'][0]['opened_sha256']

    # A second ledger can reuse the same WorkItem ID within the same scope.
    second_namespace = 'cpt-pilot-second'
    env['KYBERION_WORK_COORDINATION_NAMESPACE'] = second_namespace
    second_row = json.loads(run(
        'pnpm', '--silent', 'work', 'create-item', '--item-id', row['item_id'],
        '--title', 'Independent work in a second ledger',
        '--description', 'Same ID and scope in an independent source',
        '--status', 'archived', '--tenant-slug', 'cpt-pilot',
        '--organization-id', 'pilot-org', '--project-id', 'pilot-project',
    ))
    assert second_row['item_id'] == row['item_id']
    second_mapping = json.loads(mapping.read_text())
    second_mapping.update(source_instance=second_namespace, source_namespace=second_namespace)
    second_mapping['items'][0]['artifact'] = 'work/second-output.txt'
    mapping.write_text(json.dumps(second_mapping))
    second_preview = json.loads(run(cli, 'preview', mapping))
    second = json.loads(run(cli, 'apply', mapping, second_preview['plan_sha256']))
    first_work = first['imported'][0]['work']
    second_work = second['imported'][0]['work']
    assert first_work != second_work
    bindings = json.loads(run(control, '--settings', cpt, 'project-works', 'pilot-project'))['items']
    assert len(bindings) == 2, bindings
    print(json.dumps({
        'source': 'actual Kyberion CLI',
        'fixture': 'isolated KYBERION_ROOT',
        'work_ids': [first_work, second_work],
        'registered': len(bindings),
        'stale_plan_refused': True,
        'changed_existing_mapping_refused': True,
    }, indent=2))
